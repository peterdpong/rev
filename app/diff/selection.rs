//! Text selection over the virtualized code surface. Selection ends are
//! encoded source offsets (`state::encode_key`), so copying does not depend on
//! which rows are still painted when the gesture ends.
use std::{cell::RefCell, collections::BTreeSet, ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, HighlightStyle, Hitbox,
    HitboxBehavior, InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, StyledText, TextLayout, WeakEntity, Window, px,
};

use super::{
    DiffFile, DiffLinePosition, DiffMode, DiffSide, DiffState,
    state::{decode_key, encode_key},
};

/// A text selection: where it started and where it ends, as encoded source
/// keys, and whether the pointer is still held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextRange {
    pub anchor: Option<u64>,
    pub cursor: Option<u64>,
    pub selecting: bool,
}

impl TextRange {
    /// The selection as a source range within one side of one file, if it
    /// spans any text.
    pub(crate) fn source_range(&self) -> Option<(usize, DiffSide, Range<usize>)> {
        let (file, side, anchor) = decode_key(self.anchor?);
        let (other_file, other_side, cursor) = decode_key(self.cursor?);
        (file == other_file && side == other_side && anchor != cursor).then_some((
            file,
            side,
            anchor.min(cursor)..anchor.max(cursor),
        ))
    }
}

pub(crate) struct CodeRun {
    file: usize,
    side: DiffSide,
    line_ix: usize,
    display_range: Range<usize>,
    layout: TextLayout,
    bounds: Bounds<Pixels>,
    document: DiffFile,
}

#[derive(Default)]
pub(crate) struct SelectionGeometry {
    bounds: Bounds<Pixels>,
    runs: Vec<CodeRun>,
}

impl SelectionGeometry {
    pub fn clear(&mut self) {
        self.runs.clear();
    }

    /// The painted line nearest `point` in `anchor`'s file (and side, in split view).
    pub fn line_at(
        &self,
        point: Point<Pixels>,
        anchor: &DiffLinePosition,
        mode: DiffMode,
    ) -> Option<DiffLinePosition> {
        let run = self
            .runs
            .iter()
            .filter(|run| {
                run.document.path() == anchor.path()
                    && (mode == DiffMode::Unified || run.side == anchor.side())
            })
            .min_by(|a, b| {
                line_distance(point, a.bounds)
                    .cmp(&line_distance(point, b.bounds))
                    .then_with(|| {
                        distance_to_bounds(point, a.bounds)
                            .total_cmp(&distance_to_bounds(point, b.bounds))
                    })
            })?;

        let line = &run.document.lines(run.side)[run.line_ix];

        // A unified context row is one run for both sides; keep the anchor's side.
        let (side, line) = if run.side != anchor.side()
            && let Some(counterpart) = run.document.patch_lines()
                [run.document.patch_ix(run.side, run.line_ix)]
            .line(anchor.side())
        {
            (anchor.side(), &run.document.lines(anchor.side())[counterpart])
        } else {
            (run.side, line)
        };

        Some(DiffLinePosition::new(
            run.document.path().clone(),
            side,
            line.line_number(),
        ))
    }

    /// The widest painted source line, measured from its first text run.
    pub fn painted_width(&self) -> Pixels {
        self.runs
            .iter()
            .fold((None, px(0.), px(0.)), |(previous, left, widest), run| {
                let key = (run.file, run.side, run.line_ix);
                let left = if previous == Some(key) {
                    left
                } else {
                    run.bounds.left()
                };
                (Some(key), left, widest.max(run.bounds.right() - left))
            })
            .2
    }
    /// The source position nearest a window point. With `side`, only that
    /// side's text is considered, so a drag stays in its column.
    pub fn key_at(&self, point: Point<Pixels>, side: Option<DiffSide>) -> Option<u64> {
        let run = self.run_at(point, side)?;
        let ix = run.display_range.start + closest_boundary(run, point);
        let line = &run.document.lines(run.side)[run.line_ix];
        Some(encode_key(
            run.file,
            run.side,
            line.source().start + line.source_offset(ix),
        ))
    }

    /// The word (two clicks) or line (three) under a window point, as start and
    /// end keys.
    pub fn unit_at(&self, point: Point<Pixels>, count: usize) -> Option<(u64, u64)> {
        let run = self.run_at(point, None)?;
        let line = &run.document.lines(run.side)[run.line_ix];
        let ix =
            run.display_range.start + run.layout.index_for_position(point).unwrap_or_else(|ix| ix);
        let range = if count >= 3 {
            0..line.display().len()
        } else {
            word_range(line.display(), ix)?
        };
        let key = |ix| {
            encode_key(
                run.file,
                run.side,
                line.source().start + line.source_offset(ix),
            )
        };
        Some((key(range.start), key(range.end)))
    }

    /// Whether a window point is on a row of code text, at or after where the
    /// text starts, so presses on gutters and markers to its left don't start a
    /// text selection.
    pub fn over_text(&self, point: Point<Pixels>) -> bool {
        self.bounds.contains(&point)
            && self
                .runs
                .iter()
                .filter(|run| point.y >= run.bounds.top() && point.y < run.bounds.bottom())
                .map(|run| run.bounds.left())
                .reduce(Pixels::min)
                .is_some_and(|left| point.x >= left)
    }

    fn run_at(&self, point: Point<Pixels>, side: Option<DiffSide>) -> Option<&CodeRun> {
        let side = side.or_else(|| {
            self.runs
                .iter()
                .min_by(|a, b| {
                    distance_to_bounds(point, a.bounds)
                        .total_cmp(&distance_to_bounds(point, b.bounds))
                })
                .map(|run| run.side)
        })?;
        self.runs
            .iter()
            .filter(|run| run.side == side)
            .min_by(|a, b| {
                line_distance(point, a.bounds)
                    .cmp(&line_distance(point, b.bounds))
                    .then_with(|| {
                        distance_to_bounds(point, a.bounds)
                            .total_cmp(&distance_to_bounds(point, b.bounds))
                    })
            })
    }
}

/// The character boundary in a run nearest a point: a point over the right
/// half of a character selects up to its end.
fn closest_boundary(run: &CodeRun, point: Point<Pixels>) -> usize {
    match run.layout.index_for_position(point) {
        Err(ix) => ix,
        Ok(ix) => {
            let text = run.document.lines(run.side)[run.line_ix].chunk_text(&run.display_range);
            let next = ix
                + text
                    .get(ix..)
                    .and_then(|rest| rest.chars().next())
                    .map_or(0, char::len_utf8);
            match (
                run.layout.position_for_index(ix),
                run.layout.position_for_index(next),
            ) {
                (Some(start), Some(end))
                    if end.y == start.y && point.x >= (start.x + end.x) / 2. =>
                {
                    next
                }
                _ => ix,
            }
        }
    }
}

/// Prefer the half-open line band before proximity. Multi-click endpoints are
/// positioned at the line top, shared with the preceding line's bottom.
pub(super) fn line_distance(point: Point<Pixels>, bounds: Bounds<Pixels>) -> (bool, u32) {
    let outside = point.y < bounds.top() || point.y >= bounds.bottom();
    let distance: f32 = (point.y - bounds.center().y).abs().into();
    (outside, distance.to_bits())
}

pub(super) fn clip_highlight(range: Range<usize>, chunk: &Range<usize>) -> Option<Range<usize>> {
    let start = range.start.max(chunk.start);
    let end = range.end.min(chunk.end);
    (start < end).then(|| start - chunk.start..end - chunk.start)
}

/// The word around `offset`, consistent across rendering chunks. Classification
/// and the 128-character bound on each side follow gpui-base's text_boundary.rs,
/// which the diff used before it owned its selection.
pub(super) fn word_range(text: &str, mut offset: usize) -> Option<Range<usize>> {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let character = text[offset..].chars().next()?;
    let class = |character: char| {
        if character == '_'
            || character.is_ascii_alphanumeric()
            || matches!(character, '\u{00C0}'..='\u{024F}' | '\u{0400}'..='\u{04FF}' | '\u{1E00}'..='\u{1EFF}' | '\u{0300}'..='\u{036F}')
        {
            1
        } else if matches!(character, '\n' | '\r') {
            0
        } else if character.is_whitespace() {
            2
        } else {
            0
        }
    };
    let kind = class(character);
    let connects = |character: &char| kind != 0 && class(*character) == kind;
    let start = text[..offset]
        .chars()
        .rev()
        .take(128)
        .take_while(connects)
        .fold(offset, |offset, character| offset - character.len_utf8());
    let end = offset + character.len_utf8();
    let end = text[end..]
        .chars()
        .take(128)
        .take_while(connects)
        .fold(end, |offset, character| offset + character.len_utf8());
    Some(start..end)
}

fn distance_to_bounds(point: Point<Pixels>, bounds: Bounds<Pixels>) -> f32 {
    let dx: f32 = (bounds.left() - point.x)
        .max(point.x - bounds.right())
        .max(gpui::px(0.))
        .into();
    let dy: f32 = (bounds.top() - point.y)
        .max(point.y - bounds.bottom())
        .max(gpui::px(0.))
        .into();
    dx * dx + dy * dy
}

pub(crate) struct CodeText {
    id: ElementId,
    document: DiffFile,
    file: usize,
    side: DiffSide,
    line_ix: usize,
    range: Range<usize>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    selected: Option<(usize, DiffSide, Range<usize>)>,
    geometry: Rc<RefCell<SelectionGeometry>>,
    styled_text: Option<StyledText>,
}

impl CodeText {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: ElementId,
        document: DiffFile,
        file: usize,
        side: DiffSide,
        line_ix: usize,
        range: Range<usize>,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        selected: Option<(usize, DiffSide, Range<usize>)>,
        geometry: Rc<RefCell<SelectionGeometry>>,
    ) -> Self {
        Self {
            id,
            document,
            file,
            side,
            line_ix,
            range,
            highlights,
            selected,
            geometry,
            styled_text: None,
        }
    }
}

impl Element for CodeText {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let line = &self.document.lines(self.side)[self.line_ix];
        let mut layers = self.highlights.clone();
        if let Some((file, side, range)) = self.selected.clone()
            && file == self.file
            && side == self.side
        {
            let start = range.start.max(line.source().start);
            let end = range.end.min(line.content_end());
            if start < end {
                layers.push((
                    line.display_range(start - line.source().start..end - line.source().start),
                    HighlightStyle {
                        background_color: Some(crate::ui::theme::selection_color()),
                        ..Default::default()
                    },
                ));
            }
        }
        let layers = layers
            .into_iter()
            .filter_map(|(range, style)| {
                clip_highlight(range, &self.range).map(|range| (range, style))
            })
            .collect();
        let text = line.chunk_text(&self.range);
        self.styled_text =
            Some(StyledText::new(text).with_highlights(merge_highlights(self.range.len(), layers)));
        self.styled_text
            .as_mut()
            .unwrap()
            .request_layout(id, inspector, window, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let text = self.styled_text.as_mut().unwrap();
        text.prepaint(id, inspector, bounds, &mut (), window, cx);
        self.geometry.borrow_mut().runs.push(CodeRun {
            file: self.file,
            side: self.side,
            line_ix: self.line_ix,
            display_range: self.range.clone(),
            layout: text.layout().clone(),
            bounds,
            document: self.document.clone(),
        });
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.styled_text.as_mut().unwrap().paint(
            id,
            inspector,
            bounds,
            &mut (),
            &mut (),
            window,
            cx,
        );
    }
}

/// Later layers override only their specified fields, preserving syntax color
/// when inline and selection backgrounds overlap it.
pub(crate) fn merge_highlights(
    len: usize,
    layers: Vec<(Range<usize>, HighlightStyle)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    // Sweep range edges while retaining precedence separately for each field.
    // Syntax token counts can grow with a line; never rescan all layers per edge.
    let mut events = Vec::with_capacity(layers.len() * 2 + 2);
    for (ix, (range, _)) in layers.iter().enumerate() {
        let start = range.start.min(len);
        let end = range.end.min(len);
        if start < end {
            events.push((start, ix, true));
            events.push((end, ix, false));
        }
    }
    events.sort_unstable();
    let mut active: [BTreeSet<usize>; 7] = Default::default();
    let mut output = Vec::with_capacity(events.len() + 1);
    let mut position = 0;
    let mut event_ix = 0;
    while position < len {
        while event_ix < events.len() && events[event_ix].0 == position {
            let (_, ix, entering) = events[event_ix];
            let style = &layers[ix].1;
            let specified = [
                style.color.is_some(),
                style.background_color.is_some(),
                style.font_weight.is_some(),
                style.font_style.is_some(),
                style.underline.is_some(),
                style.strikethrough.is_some(),
                style.fade_out.is_some(),
            ];
            for (field, specified) in specified.into_iter().enumerate() {
                if specified {
                    if entering {
                        active[field].insert(ix);
                    } else {
                        active[field].remove(&ix);
                    }
                }
            }
            event_ix += 1;
        }
        let end = events.get(event_ix).map_or(len, |event| event.0);
        let mut style = HighlightStyle::default();
        macro_rules! resolve {
            ($field:ident, $ix:expr) => {
                if let Some(ix) = active[$ix].last() {
                    style.$field = layers[*ix].1.$field;
                }
            };
        }
        resolve!(color, 0);
        resolve!(background_color, 1);
        resolve!(font_weight, 2);
        resolve!(font_style, 3);
        resolve!(underline, 4);
        resolve!(strikethrough, 5);
        resolve!(fade_out, 6);
        output.push((position..end, style));
        position = end;
    }
    output
}

pub(crate) struct SelectionLayer {
    child: AnyElement,
    state: WeakEntity<DiffState>,
    geometry: Rc<RefCell<SelectionGeometry>>,
}

impl SelectionLayer {
    pub fn new(
        child: AnyElement,
        state: WeakEntity<DiffState>,
        geometry: Rc<RefCell<SelectionGeometry>>,
    ) -> Self {
        Self {
            child,
            state,
            geometry,
        }
    }
}

impl Element for SelectionLayer {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> {
        Some(ElementId::NamedInteger(
            "diff-selection".into(),
            self.state.entity_id().as_u64(),
        ))
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        {
            let mut geometry = self.geometry.borrow_mut();
            geometry.clear();
            geometry.bounds = bounds;
        }
        // Behind the child's gutters and controls, which handle their own presses.
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        hitbox
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.on_mouse_event({
            let state = self.state.clone();
            let geometry = self.geometry.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble() || event.button != MouseButton::Left {
                    return;
                }
                let starts =
                    hitbox.is_hovered(window) && geometry.borrow().over_text(event.position);
                _ = state.update(cx, |state, cx| {
                    if starts {
                        state.begin_text_selection(
                            event.position,
                            event.click_count,
                            event.modifiers.shift,
                            window,
                            cx,
                        );
                    } else {
                        state.clear_text_selection(cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let state = self.state.clone();
            move |event: &MouseMoveEvent, phase, _, cx| {
                if phase.bubble() && event.pressed_button == Some(MouseButton::Left) {
                    _ = state.update(cx, |state, cx| {
                        state.drag_text_selection(event.position, bounds, cx)
                    });
                }
            }
        });
        window.on_mouse_event({
            let state = self.state.clone();
            move |_: &MouseUpEvent, phase, _, cx| {
                if phase.bubble() {
                    _ = state.update(cx, |state, cx| state.end_text_selection(cx));
                }
            }
        });
        self.child.paint(window, cx);
    }
}
