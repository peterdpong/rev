//! Application and window bootstrap, and the window's title bar.

use gpui::prelude::*;
use gpui::*;
use smallvec::SmallVec;

/// The platform application, with the app's assets (icons) registered.
pub(crate) fn application() -> Application {
    gpui_kit::application().with_assets(crate::ui::icon::Assets)
}

/// Window defaults for a transparent title bar that `TitleBar` draws and drags.
/// Override fields as needed.
pub(crate) fn window_options() -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: Some(point(px(9.), px(9.))),
        }),
        // `TitleBar` moves the window itself. Otherwise AppKit also treats the bar as a
        // drag region, handles double clicks on its own and delays clicks on the bar's
        // controls while it waits to see whether they're double clicks.
        app_owns_titlebar_drag: true,
        // `TitleBar` draws no minimize/maximize/close buttons, so ask Linux window
        // managers to draw their own title bar.
        window_decorations: cfg!(target_os = "linux").then_some(WindowDecorations::Server),
        ..Default::default()
    }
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

/// The top bar of a window opened with `window_options`. Dragging it moves the window,
/// and double-clicking it zooms or minimizes, following the macOS setting. Controls
/// inside it keep their clicks.
#[derive(IntoElement)]
pub(crate) struct TitleBar {
    style: StyleRefinement,
    children: SmallVec<[AnyElement; 2]>,
}

impl TitleBar {
    pub(crate) fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            children: SmallVec::new(),
        }
    }
}

impl Styled for TitleBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for TitleBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Whether the current left press started on the bar itself, not on a control.
        let should_move = window.use_state(cx, |_, _| false);
        let mut bar = div()
            .id("title-bar")
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .flex_shrink_0();
        bar.style().refine(&self.style);
        bar.on_click(|event, window, _| {
            if event.click_count() == 2 {
                window.titlebar_double_click();
            }
        })
        .on_mouse_down_out(window.listener_for(&should_move, |state, _, _, _| {
            *state = false;
        }))
        .on_mouse_down(
            MouseButton::Left,
            window.listener_for(&should_move, |state, _, window, cx| {
                // Buttons and other controls prevent the default, and their clicks
                // must not become window moves on the smallest motion.
                *state = !window.default_prevented();
                // Dragging the bar never starts a text selection.
                gpui_kit::base::GlobalState::suppress_text_selection(cx);
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            window.listener_for(&should_move, |state, _, _, _| *state = false),
        )
        .on_mouse_move(window.listener_for(
            &should_move,
            |state, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    *state = false;
                } else if *state {
                    *state = false;
                    gpui_kit::base::TextSelection::end(window, cx);
                    cx.stop_active_drag(window);
                    window.start_window_move();
                }
            },
        ))
        .child(
            div()
                .id("title-bar-content")
                .h_full()
                .flex()
                .flex_row()
                .justify_between()
                .flex_1()
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .when(window.is_fullscreen(), |bar| bar.pl(rems(0.75)))
                .children(self.children),
        )
    }
}
