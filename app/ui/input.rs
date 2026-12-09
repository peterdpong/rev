//! Single-line text fields, backed by gpui_kit's input.
//!
//! Callers create state with `text_field_state`, render it with `text_field`, read it with
//! `TextFieldState::value` and write it with `TextFieldState::set_value`. A replacement
//! must keep that surface, plus IME composition, selection, clipboard and undo.

use crate::ui::theme::*;
use gpui::*;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};

pub(crate) type TextFieldState = InputState;
pub(crate) type TextField = Input;

pub(crate) fn text_field_state(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextFieldState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

/// A control-height field with the app's padding, radius, border and text size.
/// Callers set the background, border colour and any prefix.
pub(crate) fn text_field(state: &Entity<TextFieldState>) -> TextField {
    Input::new(state)
        .small()
        .min_h(px(CONTROL_HEIGHT))
        .max_h(px(CONTROL_HEIGHT))
        .px(px(CONTROL_PADDING))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .text_size(px(12.))
}
