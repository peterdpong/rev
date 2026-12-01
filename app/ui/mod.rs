//! Presentation pieces shared across screens: controls, overlays and the app palette.
//! Nothing here knows about reviews, branches, commits or pull requests.
//!
//! Everything here is built on plain GPUI.

pub mod button;
pub mod controls;
pub mod icon;
pub mod input;
pub mod markdown;
pub mod motion;
pub mod observe;
pub mod popover;
pub mod scrollbar;
pub mod selection;
pub mod shell;
pub mod theme;
pub mod tooltip;

#[cfg(test)]
pub mod test;

/// Registers the app's control key bindings and overlay state.
pub fn init(cx: &mut gpui::App) {
    input::init(cx);
    popover::init(cx);
    tooltip::init(cx);
}
