//! Single-line text fields.
//!
//! Callers create state with `text_field_state`, render it with `text_field`, read it with
//! `TextFieldState::value` and write it with `TextFieldState::set_value`. Observers of the
//! state are notified on every edit.
//!
//! The editing core is adapted from gpui's `examples/input.rs` (Apache-2.0): it implements
//! `EntityInputHandler`, which is how the platform's IME composes text into the field. On
//! top of that it adds word and line movement, undo, double-click word selection, horizontal
//! scrolling, a prefix slot, a clear button and a disabled state.
use crate::ui::controls::ICON_BUTTON_SIZE;
use crate::ui::icon::{Icon, IconName};
use crate::ui::theme::*;
use gpui::prelude::*;
use gpui::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation as _;

/// Key context of a focused text field.
pub(crate) const CONTEXT: &str = "TextField";

actions!(
    text_field,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToStart,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectToStart,
        SelectToEnd,
        SelectAll,
        Home,
        End,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        ShowCharacterPalette,
    ]
);

pub(crate) fn init(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("shift-backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("ctrl-d", Delete, context),
        KeyBinding::new("alt-backspace", DeleteWordLeft, context),
        KeyBinding::new("ctrl-w", DeleteWordLeft, context),
        KeyBinding::new("alt-delete", DeleteWordRight, context),
        KeyBinding::new("cmd-backspace", DeleteToStart, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("ctrl-b", Left, context),
        KeyBinding::new("ctrl-f", Right, context),
        KeyBinding::new("alt-left", WordLeft, context),
        KeyBinding::new("alt-right", WordRight, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("alt-shift-left", SelectWordLeft, context),
        KeyBinding::new("alt-shift-right", SelectWordRight, context),
        KeyBinding::new("cmd-shift-left", SelectToStart, context),
        KeyBinding::new("cmd-shift-right", SelectToEnd, context),
        KeyBinding::new("shift-home", SelectToStart, context),
        KeyBinding::new("shift-end", SelectToEnd, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("ctrl-a", Home, context),
        KeyBinding::new("ctrl-e", End, context),
        KeyBinding::new("up", Home, context),
        KeyBinding::new("down", End, context),
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-z", Undo, context),
        KeyBinding::new("cmd-shift-z", Redo, context),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, context),
    ]);
}

pub(crate) fn text_field_state(
    placeholder: impl Into<SharedString>,
    _window: &mut Window,
    cx: &mut App,
) -> Entity<TextFieldState> {
    let placeholder = placeholder.into();
    cx.new(|cx| TextFieldState {
        focus_handle: cx.focus_handle().tab_stop(true),
        content: SharedString::default(),
        placeholder,
        selected_range: 0..0,
        selection_reversed: false,
        marked_range: None,
        last_layout: None,
        last_bounds: None,
        scroll_x: px(0.),
        is_selecting: false,
        disabled: false,
        undo: Vec::new(),
        redo: Vec::new(),
        coalesce_typing: false,
    })
}

#[derive(Clone)]
struct Snapshot {
    content: SharedString,
    selected_range: Range<usize>,
}

/// The text of one field, its selection and IME composition, and its undo history.
pub(crate) struct TextFieldState {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    /// The IME composition in progress, if any.
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled left to keep the cursor visible.
    scroll_x: Pixels,
    is_selecting: bool,
    disabled: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Whether the last edit was typing, so the next keystroke joins its undo step.
    coalesce_typing: bool,
}

impl TextFieldState {
    pub(crate) fn value(&self) -> SharedString {
        self.content.clone()
    }

    /// Replaces the whole text and puts the cursor at the end. Not undoable.
    pub(crate) fn set_value(
        &mut self,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.content = value.into();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.undo.clear();
        self.redo.clear();
        self.coalesce_typing = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }

    // --- Editing ---------------------------------------------------------------

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
        }
    }

    /// Replaces `range` with `text`, recording an undo step unless this continues
    /// a run of typing.
    fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        if !(typing && self.coalesce_typing) {
            self.undo.push(self.snapshot());
        }
        self.redo.clear();
        self.coalesce_typing = typing;
        self.content = format!(
            "{}{text}{}",
            &self.content[..range.start],
            &self.content[range.end..]
        )
        .into();
        let cursor = range.start + text.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn restore(&mut self, snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        self.content = snapshot.content;
        self.selected_range = snapshot.selected_range;
        self.selection_reversed = false;
        self.marked_range = None;
        self.coalesce_typing = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    /// Deletes the selection, or from the cursor to `target` if nothing is selected.
    fn delete_to(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        let range = if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            cursor.min(target)..cursor.max(target)
        } else {
            self.selected_range.clone()
        };
        if range.is_empty() {
            window.play_system_bell();
            return;
        }
        self.edit(range, "", false, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_to(self.previous_word_start(self.cursor_offset()), window, cx);
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_to(self.next_word_end(self.cursor_offset()), window, cx);
    }

    fn delete_to_start(&mut self, _: &DeleteToStart, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(0, window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(snapshot, window, cx);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(snapshot, window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace(['\r', '\n'], " ");
            self.edit(self.selected_range.clone(), &text, false, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            self.copy(&Copy, window, cx);
            self.edit(self.selected_range.clone(), "", false, window, cx);
        }
    }

    pub(crate) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.content.is_empty() {
            self.edit(0..self.content.len(), "", false, window, cx);
        }
    }

    // --- Movement and selection ----------------------------------------------------

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous_word_start(self.cursor_offset()), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word_end(self.cursor_offset()), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(self.previous_word_start(self.cursor_offset()), window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(self.next_word_end(self.cursor_offset()), window, cx);
    }

    fn select_to_start(&mut self, _: &SelectToStart, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.coalesce_typing = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.coalesce_typing = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    /// The start of the word before `offset`, skipping any spaces and punctuation
    /// in between, like macOS's Option-Left.
    fn previous_word_start(&self, offset: usize) -> usize {
        let mut words = self.content[..offset].split_word_bound_indices().rev();
        words
            .find(|(_, word)| word.chars().any(char::is_alphanumeric))
            .map_or(0, |(start, _)| start)
    }

    /// The end of the word after `offset`, like macOS's Option-Right.
    fn next_word_end(&self, offset: usize) -> usize {
        self.content[offset..]
            .split_word_bound_indices()
            .find(|(_, word)| word.chars().any(char::is_alphanumeric))
            .map_or(self.content.len(), |(start, word)| {
                offset + start + word.len()
            })
    }

    /// The word (or run of other characters) around `offset`.
    fn word_range(&self, offset: usize) -> Range<usize> {
        self.content
            .split_word_bound_indices()
            .map(|(start, word)| start..start + word.len())
            .find(|range| range.contains(&offset) || range.end == offset)
            .unwrap_or(offset..offset)
    }

    // --- Mouse -------------------------------------------------------------------

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        line.closest_index_for_x(position.x - bounds.left() + self.scroll_x)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        self.focus_handle.focus(window, cx);
        let index = self.index_for_mouse_position(event.position);
        match event.click_count {
            2 => {
                let word = self.word_range(index);
                self.move_to(word.start, window, cx);
                self.select_to(word.end, window, cx);
            }
            3.. => self.select_all(&SelectAll, window, cx),
            _ => {
                self.is_selecting = true;
                if event.modifiers.shift {
                    self.select_to(index, window, cx);
                } else {
                    self.move_to(index, window, cx)
                }
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    // --- UTF-16 offsets, for the platform input handler ---------------------------------

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }
}

impl Focusable for TextFieldState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextFieldState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.edit(range, new_text, true, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        // A composition starts an undo step; its updates don't add more.
        if self.marked_range.is_none() {
            self.undo.push(self.snapshot());
            self.redo.clear();
        }
        self.coalesce_typing = true;
        self.content = format!(
            "{}{new_text}{}",
            &self.content[..range.start],
            &self.content[range.end..]
        )
        .into();
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let left = bounds.left() - self.scroll_x;
        Some(Bounds::from_corners(
            point(left + last_layout.x_for_index(range.start), bounds.top()),
            point(left + last_layout.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.content {
            return None;
        }
        let utf8_index = last_layout.closest_index_for_x(line_point.x + self.scroll_x);
        Some(self.offset_to_utf16(utf8_index))
    }
}

/// Draws the text, selection, composition underline and cursor, and registers the
/// field with the platform's input handler while focused.
struct TextElement {
    input: Entity<TextFieldState>,
}

struct PrepaintState {
    line: ShapedLine,
    scroll_x: Pixels,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.flex_grow = 1.;
        style.flex_shrink = 1.;
        style.min_size.width = px(0.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), rgb(MUTED).into())
        } else {
            (content, style.color)
        };
        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input.marked_range.as_ref() {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        // Scroll just enough to keep the cursor in view.
        let cursor_x = if input.content.is_empty() {
            px(0.)
        } else {
            line.x_for_index(cursor)
        };
        let caret = px(CARET_WIDTH);
        let mut scroll_x = input.scroll_x;
        if cursor_x - scroll_x > bounds.size.width - caret {
            scroll_x = cursor_x - bounds.size.width + caret;
        }
        if cursor_x < scroll_x {
            scroll_x = cursor_x;
        }
        let overflow = (line.width - bounds.size.width + caret).max(px(0.));
        scroll_x = scroll_x.clamp(px(0.), overflow);

        let left = bounds.left() - scroll_x;
        let (selection, cursor) = if selected_range.is_empty() {
            let cursor = fill(
                Bounds::new(
                    point(left + cursor_x, bounds.top()),
                    size(caret, bounds.size.height),
                ),
                rgb(TEXT),
            );
            (None, Some(cursor))
        } else {
            let selection = fill(
                Bounds::from_corners(
                    point(left + line.x_for_index(selected_range.start), bounds.top()),
                    point(left + line.x_for_index(selected_range.end), bounds.bottom()),
                ),
                rgba(SELECTION),
            );
            (Some(selection), None)
        };
        PrepaintState {
            line,
            scroll_x,
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, disabled) = {
            let input = self.input.read(cx);
            (input.focus_handle.clone(), input.disabled)
        };
        if !disabled {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        let line = prepaint.line.clone();
        let scroll_x = prepaint.scroll_x;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection)
            }
            _ = line.paint(
                point(bounds.left() - scroll_x, bounds.top()),
                window.line_height(),
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if focus_handle.is_focused(window)
                && let Some(cursor) = prepaint.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

const CARET_WIDTH: f32 = 1.5;

type Handler<A> = fn(&mut TextFieldState, &A, &mut Window, &mut Context<TextFieldState>);

/// Runs an action handler on the field's state unless it's disabled.
fn listener<A: Action>(
    state: &Entity<TextFieldState>,
    handler: Handler<A>,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |action, window, cx| {
        state.update(cx, |state, cx| {
            if !state.disabled {
                handler(state, action, window, cx)
            }
        })
    }
}

/// A control-height field with the app's padding, radius, border and text size.
/// Callers set the background, border colour and any prefix.
pub(crate) fn text_field(state: &Entity<TextFieldState>) -> TextField {
    TextField {
        state: state.clone(),
        id: None,
        style: StyleRefinement::default(),
        prefix: None,
        cleanable: false,
        focus_bordered: true,
        disabled: false,
        label: None,
    }
    .h(px(CONTROL_HEIGHT))
    .px(px(CONTROL_PADDING))
    .gap(px(UI_SPACING))
    .rounded(px(CONTROL_RADIUS))
    .border_1()
    .text_size(px(12.))
}

#[derive(IntoElement)]
pub(crate) struct TextField {
    state: Entity<TextFieldState>,
    id: Option<ElementId>,
    style: StyleRefinement,
    prefix: Option<AnyElement>,
    cleanable: bool,
    focus_bordered: bool,
    disabled: bool,
    label: Option<SharedString>,
}

impl TextField {
    pub(crate) fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Drawn before the text, such as a search icon.
    pub(crate) fn prefix(mut self, prefix: impl IntoElement) -> Self {
        self.prefix = Some(prefix.into_any_element());
        self
    }

    /// Shows a clear button while the field has text.
    pub(crate) fn cleanable(mut self, cleanable: bool) -> Self {
        self.cleanable = cleanable;
        self
    }

    /// Whether the border takes the focus colour while the field is focused.
    pub(crate) fn focus_bordered(mut self, focus_bordered: bool) -> Self {
        self.focus_bordered = focus_bordered;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl Styled for TextField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state;
        let disabled = self.disabled;
        state.update(cx, |state, _| state.disabled = disabled);
        let (focus_handle, value, placeholder) = {
            let state = state.read(cx);
            (
                state.focus_handle.clone(),
                state.content.clone(),
                state.placeholder.clone(),
            )
        };
        let focused = focus_handle.is_focused(window);
        let id = self
            .id
            .unwrap_or_else(|| ElementId::Integer(state.entity_id().as_u64()));

        let mut field = div()
            .id(id)
            .flex()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .role(Role::TextInput)
            .when_some(self.label, |d, label| d.aria_label(label))
            .aria_value(value.clone())
            .aria_placeholder(placeholder)
            .when(!disabled || focused, |d| {
                d.track_focus(&focus_handle.clone().tab_stop(!disabled))
            })
            .key_context(CONTEXT)
            .cursor(if disabled {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .when(disabled, |d| d.opacity(0.5))
            .on_action(listener(&state, TextFieldState::backspace))
            .on_action(listener(&state, TextFieldState::delete))
            .on_action(listener(&state, TextFieldState::delete_word_left))
            .on_action(listener(&state, TextFieldState::delete_word_right))
            .on_action(listener(&state, TextFieldState::delete_to_start))
            .on_action(listener(&state, TextFieldState::left))
            .on_action(listener(&state, TextFieldState::right))
            .on_action(listener(&state, TextFieldState::word_left))
            .on_action(listener(&state, TextFieldState::word_right))
            .on_action(listener(&state, TextFieldState::select_left))
            .on_action(listener(&state, TextFieldState::select_right))
            .on_action(listener(&state, TextFieldState::select_word_left))
            .on_action(listener(&state, TextFieldState::select_word_right))
            .on_action(listener(&state, TextFieldState::select_to_start))
            .on_action(listener(&state, TextFieldState::select_to_end))
            .on_action(listener(&state, TextFieldState::select_all))
            .on_action(listener(&state, TextFieldState::home))
            .on_action(listener(&state, TextFieldState::end))
            .on_action(listener(&state, TextFieldState::copy))
            .on_action(listener(&state, TextFieldState::cut))
            .on_action(listener(&state, TextFieldState::paste))
            .on_action(listener(&state, TextFieldState::undo))
            .on_action(listener(&state, TextFieldState::redo))
            .on_action(listener(&state, TextFieldState::show_character_palette))
            .on_mouse_down(MouseButton::Left, {
                let state = state.clone();
                move |event, window, cx| {
                    state.update(cx, |state, cx| state.on_mouse_down(event, window, cx))
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let state = state.clone();
                move |event, window, cx| {
                    state.update(cx, |state, cx| state.on_mouse_up(event, window, cx))
                }
            })
            .on_mouse_up_out(MouseButton::Left, {
                let state = state.clone();
                move |event, window, cx| {
                    state.update(cx, |state, cx| state.on_mouse_up(event, window, cx))
                }
            })
            .on_mouse_move({
                let state = state.clone();
                move |event, window, cx| {
                    state.update(cx, |state, cx| state.on_mouse_move(event, window, cx))
                }
            })
            .children(self.prefix)
            .child(TextElement {
                input: state.clone(),
            })
            .when(self.cleanable && !value.is_empty() && !disabled, |d| {
                let state = state.clone();
                d.child(
                    div()
                        .id("clear")
                        .debug_selector(|| "clear".into())
                        .role(Role::Button)
                        .aria_label("Clear")
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .size(px(ICON_BUTTON_SIZE - 8.))
                        .rounded_full()
                        .text_color(rgb(MUTED))
                        .cursor(CursorStyle::Arrow)
                        .hover(|d| d.text_color(rgb(TEXT)).bg(rgb(HOVER)))
                        .child(Icon::new(IconName::Close).size(px(12.)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            state.update(cx, |state, cx| {
                                state.clear(window, cx);
                                state.focus(window, cx);
                            })
                        }),
                )
            });
        field.style().refine(&self.style);
        if focused && self.focus_bordered {
            field = field.border_color(rgb(FOCUS));
        }
        field
    }
}

#[cfg(test)]
mod tests {
    use super::{TextFieldState, text_field, text_field_state};
    use gpui::{
        Context, Entity, IntoElement, Modifiers, Render, TestAppContext, Window, div, prelude::*,
    };

    struct Host {
        field: Entity<TextFieldState>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(gpui::px(240.)).child(
                text_field(&self.field)
                    .id("field")
                    .cleanable(true)
                    .aria_label("Field"),
            )
        }
    }

    fn host(cx: &mut TestAppContext) -> (Entity<TextFieldState>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::ui::theme::init(cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| Host {
            field: text_field_state("Type here", window, cx),
        });
        let field = host.read_with(cx, |host, _| host.field.clone());
        cx.run_until_parked();
        cx.update(|window, cx| field.update(cx, |input, cx| input.focus(window, cx)));
        cx.run_until_parked();
        (field, cx)
    }

    fn value(field: &Entity<TextFieldState>, cx: &mut gpui::VisualTestContext) -> String {
        field.read_with(cx, |input, _| input.value().to_string())
    }

    #[gpui::test]
    fn typing_editing_and_clearing(cx: &mut TestAppContext) {
        let (field, cx) = host(cx);

        cx.simulate_input("héllo wörld");
        assert_eq!(value(&field, cx), "héllo wörld");

        cx.simulate_keystrokes("alt-backspace");
        assert_eq!(value(&field, cx), "héllo ");

        cx.simulate_keystrokes("cmd-a backspace");
        assert_eq!(value(&field, cx), "");

        cx.simulate_input("x");
        cx.run_until_parked();
        let clear = cx.debug_bounds("clear").expect("clear button is shown");
        cx.simulate_click(clear.center(), Modifiers::default());
        assert_eq!(value(&field, cx), "");
        cx.run_until_parked();
        assert!(cx.debug_bounds("clear").is_none());
    }

    #[gpui::test]
    fn movement_undo_and_clipboard(cx: &mut TestAppContext) {
        let (field, cx) = host(cx);
        cx.simulate_input("one two");
        cx.simulate_keystrokes("alt-left alt-shift-right cmd-x");
        assert_eq!(value(&field, cx), "one ");
        cx.simulate_keystrokes("cmd-left cmd-v space");
        assert_eq!(value(&field, cx), "two one ");

        cx.simulate_keystrokes("cmd-z");
        assert_eq!(value(&field, cx), "twoone ");
        cx.simulate_keystrokes("cmd-z cmd-z");
        assert_eq!(value(&field, cx), "one two");
        cx.simulate_keystrokes("cmd-shift-z");
        assert_eq!(value(&field, cx), "one ");
    }

    #[gpui::test]
    fn disabled_fields_ignore_input(cx: &mut TestAppContext) {
        let (field, cx) = host(cx);
        cx.update(|_, cx| field.update(cx, |input, _| input.disabled = true));
        cx.simulate_input("x");
        cx.simulate_keystrokes("backspace");
        assert_eq!(value(&field, cx), "");
    }
}
