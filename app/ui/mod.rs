//! Presentation pieces shared across screens: controls, overlays and the app palette.
//! Nothing here knows about reviews, branches, commits or pull requests.
//!
//! This is also the only place outside `diff/` that names `gpui_kit`. Feature modules
//! use plain GPUI through the crate's `gpui` alias, and reach the kit's components
//! through the modules below. To replace a kit component, change its module here.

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

/// Registers the kit's global state (its theme, input key bindings and overlay roots)
/// and the app's own overlay bindings. Call before `theme::init`, which overrides the
/// kit theme's mode.
pub fn init(cx: &mut gpui::App) {
    gpui_kit::init(cx);
    input::init(cx);
    popover::init(cx);
    tooltip::init(cx);
}
