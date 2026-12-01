//! Hover tooltips, drawn centred under their trigger after a short delay. One
//! tooltip shows at a time; moving straight to another trigger shows its
//! tooltip at once.
use crate::ui::controls::{HEADER_PILL_HEIGHT, HEADER_PILL_LINE_HEIGHT, HEADER_PILL_PADDING};
use crate::ui::popover::POPOVER_RADIUS;
use crate::ui::theme::*;
use gpui::prelude::*;
use gpui::*;
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

/// How long the pointer rests on a trigger before its tooltip shows.
const SHOW_DELAY: Duration = Duration::from_millis(500);
/// After a tooltip hides, another shows without delay for this long.
const GRACE_PERIOD: Duration = Duration::from_millis(300);
/// Tooltips paint above popovers.
const TOOLTIP_PRIORITY: usize = 200;

#[derive(Clone)]
struct Shown {
    window: AnyWindowHandle,
    label: SharedString,
    trigger: Bounds<Pixels>,
}

#[derive(Default)]
struct Tooltips {
    shown: Option<Shown>,
    hidden_at: Option<Instant>,
    pending: Option<Task<()>>,
}

impl Global for Tooltips {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Tooltips::default());
}

fn show(shown: Shown, window: &mut Window, cx: &mut App) {
    let Some(tooltips) = cx.try_global::<Tooltips>() else {
        return;
    };
    let now = cx.background_executor().now();
    let immediate = tooltips.shown.is_some()
        || tooltips
            .hidden_at
            .is_some_and(|hidden| now.saturating_duration_since(hidden) < GRACE_PERIOD);
    if immediate {
        let tooltips = cx.global_mut::<Tooltips>();
        tooltips.pending = None;
        tooltips.shown = Some(shown);
        window.refresh();
        return;
    }
    let handle = window.window_handle();
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(SHOW_DELAY).await;
        _ = cx.update(|cx| {
            let tooltips = cx.global_mut::<Tooltips>();
            tooltips.pending = None;
            tooltips.shown = Some(shown);
            _ = handle.update(cx, |_, window, _| window.refresh());
        });
    });
    cx.global_mut::<Tooltips>().pending = Some(task);
}

fn hide(window: &mut Window, cx: &mut App) {
    let now = cx.background_executor().now();
    if !cx.has_global::<Tooltips>() {
        return;
    }
    let tooltips = cx.global_mut::<Tooltips>();
    tooltips.pending = None;
    if tooltips.shown.take().is_some() {
        tooltips.hidden_at = Some(now);
        window.refresh();
    }
}

/// Draws the window's tooltip, if one is showing. Put one in the window's root
/// view; where doesn't matter.
#[derive(IntoElement)]
pub(crate) struct TooltipLayer;

impl RenderOnce for TooltipLayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = cx
            .try_global::<Tooltips>()
            .and_then(|tooltips| tooltips.shown.clone())
            .filter(|shown| shown.window == window.window_handle());
        div().when_some(shown, |d, shown| {
            d.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopCenter)
                        .position(shown.trigger.bottom_center())
                        .snap_to_window()
                        .child(
                            div()
                                .debug_selector(|| "tooltip".into())
                                .child(tooltip(shown.label)),
                        ),
                )
                .with_priority(TOOLTIP_PRIORITY),
            )
        })
    }
}

fn tooltip(label: SharedString) -> Stateful<Div> {
    div()
        .id("tooltip-label")
        .role(Role::Tooltip)
        .font_family(".AppleSystemUIFont")
        .text_size(px(12.))
        .line_height(px(HEADER_PILL_LINE_HEIGHT))
        .text_color(rgb(TEXT))
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(CONTROL_BORDER))
        .rounded(px(POPOVER_RADIUS))
        .shadow_md()
        .m(px(UI_SPACING))
        .px(px(HEADER_PILL_PADDING))
        .py(px((HEADER_PILL_HEIGHT - HEADER_PILL_LINE_HEIGHT) / 2. - 1.))
        .child(label)
}

pub(crate) trait TooltipExt: StatefulInteractiveElement + ParentElement + Sized {
    fn with_tooltip(self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measure = bounds.clone();
        self.child(
            canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
        .on_hover(move |hovered, window, cx| {
            if *hovered {
                let shown = Shown {
                    window: window.window_handle(),
                    label: label.clone(),
                    trigger: bounds.get(),
                };
                show(shown, window, cx);
            } else {
                hide(window, cx);
            }
        })
        .on_mouse_down(MouseButton::Left, |_, window, cx| hide(window, cx))
        .on_scroll(|_, window, cx| hide(window, cx))
    }
}

impl<E: StatefulInteractiveElement + ParentElement> TooltipExt for E {}

#[cfg(test)]
mod tests {
    use super::{HEADER_PILL_HEIGHT, TooltipLayer, init, tooltip};
    use crate::ui::controls::icon_button;
    use crate::ui::icon::IconName;
    use crate::ui::theme::UI_SPACING;
    use gpui::{
        Context, IntoElement, Modifiers, ParentElement as _, Render, TestAppContext, Window, div,
        point, prelude::*, px,
    };
    use std::time::Duration;

    struct TooltipHost;

    impl Render for TooltipHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().flex().items_start().child(
                div()
                    .debug_selector(|| "tooltip-host".into())
                    .child(tooltip("Open repository".into())),
            )
        }
    }

    #[gpui::test]
    fn tooltips_are_as_tall_as_a_header_pill(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::ui::theme::init(cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| TooltipHost);
        cx.update(|window, cx| {
            window.refresh();
            _ = window.draw(cx);
        });
        let host = cx.debug_bounds("tooltip-host").unwrap();
        assert_eq!(host.size.height, px(HEADER_PILL_HEIGHT + UI_SPACING * 2.));
    }

    struct TriggerHost;

    impl Render for TriggerHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .pl(px(200.))
                .pt(px(40.))
                .child(
                    icon_button("trigger", "Open repository", IconName::Copy)
                        .debug_selector(|| "trigger".into()),
                )
                .child(TooltipLayer)
        }
    }

    #[gpui::test]
    fn tooltips_sit_under_their_trigger(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::ui::theme::init(cx);
            init(cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| TriggerHost);
        cx.run_until_parked();
        let trigger = cx.debug_bounds("trigger").unwrap();
        cx.simulate_mouse_move(
            trigger.origin + point(px(2.), px(2.)),
            None,
            Modifiers::default(),
        );
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        let tooltip = cx.debug_bounds("tooltip").expect("tooltip is shown");
        assert!(tooltip.top() <= trigger.bottom());
        assert!(tooltip.top() + px(UI_SPACING) > trigger.bottom());
        assert!((tooltip.center().x - trigger.center().x).abs() <= px(1.));
    }
}
