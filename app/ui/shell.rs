//! Application and window bootstrap, and the window's title bar.

use gpui::*;

pub(crate) use gpui_kit::component::TitleBar;

/// The platform application, with the kit's bundled assets (icons) registered.
pub(crate) fn application() -> Application {
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets)
}

/// Window defaults for a transparent, draggable title bar. Override fields as needed.
pub(crate) fn window_options() -> WindowOptions {
    TitleBar::window_options()
}

/// Opens a window whose content is wrapped in the kit's root, which hosts overlays
/// such as tooltips.
pub(crate) fn open_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> anyhow::Result<(AnyWindowHandle, Entity<V>)> {
    gpui_kit::open_window(options, cx, build)
}
