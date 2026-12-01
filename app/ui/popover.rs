use crate::ui::controls::*;
use crate::ui::motion;
use crate::ui::theme::*;
use gpui::prelude::*;
use gpui::*;
use std::rc::Rc;

actions!(ui_popover, [FocusNext, FocusPrev, Dismiss]);

/// Key context of an element that keeps Tab focus inside itself. Include it in
/// the element's own key context (`"MyPopover FocusTrap"`) and call
/// [`FocusTrapElement::focus_trap`].
pub(crate) const FOCUS_TRAP: &str = "FocusTrap";
const POPOVER: &str = "Popover";
const POPOVER_CONTENT: &str = "PopoverContent";
/// Keeps popup content off the window's edges.
const WINDOW_MARGIN: Pixels = px(8.);
/// Popups paint above ordinary deferred elements.
const POPUP_PRIORITY: usize = 100;

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        // Anywhere: the root view moves focus along the window's tab order.
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrev, None),
        KeyBinding::new("tab", FocusNext, Some(FOCUS_TRAP)),
        KeyBinding::new("shift-tab", FocusPrev, Some(FOCUS_TRAP)),
        KeyBinding::new("escape", Dismiss, Some(POPOVER_CONTENT)),
    ]);
}

/// Moves focus with Tab and Shift-Tab. Put it on the window's root view; focus
/// traps inside it take precedence.
pub(crate) trait TabNavigation: InteractiveElement + Sized {
    fn tab_navigation(self) -> Self {
        self.on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrev, window, cx| window.focus_prev(cx))
    }
}

impl<E: InteractiveElement> TabNavigation for E {}

/// Keeps Tab and Shift-Tab focus inside an element while it holds focus.
pub(crate) trait FocusTrapElement: InteractiveElement + Sized {
    fn focus_trap(self, handle: &FocusHandle) -> Self {
        let next = handle.clone();
        let prev = handle.clone();
        self.track_focus(handle)
            .on_action(move |_: &FocusNext, window, cx| {
                cycle_focus(&next, window, cx, Window::focus_next)
            })
            .on_action(move |_: &FocusPrev, window, cx| {
                cycle_focus(&prev, window, cx, Window::focus_prev)
            })
    }
}

impl<E: InteractiveElement> FocusTrapElement for E {}

/// Moves focus along the window's tab order until it lands inside `trap`
/// again, so leaving one end wraps to the other.
fn cycle_focus(
    trap: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
    step: fn(&mut Window, &mut App),
) {
    // The tab order can't be longer than this in practice; it bounds the loop
    // if nothing inside the trap is focusable.
    for _ in 0..256 {
        step(window, cx);
        if trap.contains_focused(window, cx) {
            return;
        }
    }
    trap.focus(window, cx);
}

/// Content drawn next to a trigger, above everything else, and kept inside the
/// window. The trigger's bounds come from the previous frame, so content
/// appears one frame after the trigger is first drawn.
#[derive(IntoElement)]
pub(crate) struct Popup {
    id: ElementId,
    base: Stateful<Div>,
    anchor: Anchor,
    offset: Pixels,
    trigger: AnyElement,
    content: Option<AnyElement>,
}

#[derive(Default)]
struct TriggerBounds(Option<Bounds<Pixels>>);

impl Popup {
    pub(crate) fn new(id: impl Into<ElementId>, trigger: impl IntoElement) -> Self {
        let id = id.into();
        Self {
            base: div().id(id.clone()),
            id,
            anchor: Anchor::TopLeft,
            offset: px(0.),
            trigger: trigger.into_any_element(),
            content: None,
        }
    }

    /// Which corner of the content meets the trigger. `TopLeft` puts the
    /// content under the trigger, left edges aligned.
    pub(crate) fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// The gap between the trigger and the content.
    pub(crate) fn offset(mut self, offset: Pixels) -> Self {
        self.offset = offset;
        self
    }

    pub(crate) fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }
}

/// Where the content's `anchor` corner goes for a trigger at `trigger`.
fn anchor_position(anchor: Anchor, trigger: Bounds<Pixels>, offset: Pixels) -> Point<Pixels> {
    match anchor {
        Anchor::TopLeft => trigger.bottom_left() + point(px(0.), offset),
        Anchor::TopCenter => trigger.bottom_center() + point(px(0.), offset),
        Anchor::TopRight => trigger.bottom_right() + point(px(0.), offset),
        Anchor::BottomLeft => trigger.origin - point(px(0.), offset),
        Anchor::BottomCenter => trigger.top_center() - point(px(0.), offset),
        Anchor::BottomRight => trigger.top_right() - point(px(0.), offset),
        Anchor::LeftCenter => trigger.right_center() + point(offset, px(0.)),
        Anchor::RightCenter => trigger.left_center() - point(offset, px(0.)),
    }
}

impl Styled for Popup {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for Popup {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for Popup {}

impl RenderOnce for Popup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state((self.id, "trigger-bounds"), cx, |_, _| {
            TriggerBounds::default()
        });
        let has_content = self.content.is_some();
        let measure = {
            let state = state.clone();
            move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                let first = state.update(cx, |state, _| state.0.replace(bounds).is_none());
                if first && has_content {
                    window.request_animation_frame();
                }
            }
        };
        let root = self.base.relative().child(self.trigger).child(
            canvas(measure, |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        );
        let (Some(content), Some(trigger)) = (self.content, state.read(cx).0) else {
            return root;
        };
        root.child(
            deferred(
                anchored()
                    .anchor(self.anchor)
                    .position(anchor_position(self.anchor, trigger, self.offset))
                    .snap_to_window_with_margin(WINDOW_MARGIN)
                    .child(div().occlude().child(content)),
            )
            .with_priority(POPUP_PRIORITY),
        )
    }
}

type OpenChange = Rc<dyn Fn(&bool, &mut Window, &mut App)>;
type ContentBuilder = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

struct PopoverState {
    focus: FocusHandle,
    open: bool,
    /// What had focus before the popover opened, restored when it closes.
    previous_focus: Option<FocusHandle>,
}

/// A [`Popup`] that a click (or Return/Space on the trigger) toggles. While
/// open, its content takes focus, Escape or a click outside closes it, and
/// closing returns focus to where it was.
#[derive(IntoElement)]
pub(crate) struct Popover {
    id: ElementId,
    style: StyleRefinement,
    anchor: Anchor,
    offset: Pixels,
    open: Option<bool>,
    focus: Option<FocusHandle>,
    trigger: Option<AnyElement>,
    content: Option<ContentBuilder>,
    on_open_change: Option<OpenChange>,
}

impl Popover {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            anchor: Anchor::TopLeft,
            offset: px(0.),
            open: None,
            focus: None,
            trigger: None,
            content: None,
            on_open_change: None,
        }
    }

    pub(crate) fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    pub(crate) fn offset(mut self, offset: Pixels) -> Self {
        self.offset = offset;
        self
    }

    /// Makes the popover controlled: it is open exactly when `open` is.
    pub(crate) fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    /// The handle the content focuses when the popover opens, instead of the
    /// popover's own.
    pub(crate) fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub(crate) fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    /// Called when the user opens or closes the popover. Not called when
    /// [`open`](Self::open) changes it.
    pub(crate) fn on_open_change(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Rc::new(handler));
        self
    }

    pub(crate) fn content<E: IntoElement>(
        mut self,
        content: impl FnOnce(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.content = Some(Box::new(move |window, cx| {
            content(window, cx).into_any_element()
        }));
        self
    }
}

impl Styled for Popover {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// Opens or closes `state`. `announce` reports the change to the owner and
/// moves focus straight away; a controlled change moves focus after the frame.
fn set_open(
    state: &Entity<PopoverState>,
    open: bool,
    focus: Option<FocusHandle>,
    on_open_change: Option<OpenChange>,
    window: &mut Window,
    cx: &mut App,
) {
    enum FocusMove {
        To(FocusHandle),
        Blur,
        Stay,
    }
    let announce = on_open_change.is_some();
    let Some(move_focus) = state.update(cx, |state, cx| {
        if state.open == open {
            return None;
        }
        state.open = open;
        cx.notify();
        if open {
            state.previous_focus = window.focused(cx);
            return Some(FocusMove::To(focus.unwrap_or_else(|| state.focus.clone())));
        }
        let previous = state.previous_focus.take();
        let inside = state.focus.contains_focused(window, cx)
            || focus.is_some_and(|focus| focus.contains_focused(window, cx));
        Some(match (inside, previous) {
            (false, _) => FocusMove::Stay,
            (true, Some(previous)) => FocusMove::To(previous),
            (true, None) => FocusMove::Blur,
        })
    }) else {
        return;
    };
    let apply = move |window: &mut Window, cx: &mut App| match move_focus {
        FocusMove::To(handle) => handle.focus(window, cx),
        FocusMove::Blur => window.blur(cx),
        FocusMove::Stay => {}
    };
    if announce {
        apply(window, cx);
    } else {
        window.defer(cx, apply);
    }
    if let Some(on_open_change) = on_open_change {
        on_open_change(&open, window, cx);
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| PopoverState {
            focus: cx.focus_handle(),
            open: false,
            previous_focus: None,
        });
        if let Some(open) = self.open {
            set_open(&state, open, self.focus.clone(), None, window, cx);
        }
        let open = state.read(cx).open;
        let own_focus = state.read(cx).focus.clone();
        let parent = window.current_view();
        let toggle = {
            let state = state.clone();
            let focus = self.focus.clone();
            let on_open_change = self.on_open_change.clone();
            move |open: bool, window: &mut Window, cx: &mut App| {
                set_open(
                    &state,
                    open,
                    focus.clone(),
                    Some(
                        on_open_change
                            .clone()
                            .unwrap_or_else(|| Rc::new(|_, _, _| {})),
                    ),
                    window,
                    cx,
                );
                cx.notify(parent);
            }
        };

        let mut popup = Popup::new(
            self.id,
            self.trigger.unwrap_or_else(|| div().into_any_element()),
        )
        .anchor(self.anchor)
        .offset(self.offset)
        .key_context(POPOVER)
        .on_mouse_down(MouseButton::Left, {
            let toggle = toggle.clone();
            move |_, window, cx| {
                cx.stop_propagation();
                toggle(!open, window, cx);
            }
        })
        .on_key_down({
            let toggle = toggle.clone();
            move |event, window, cx| {
                if !open && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    toggle(true, window, cx);
                }
            }
        });
        popup.style().refine(&self.style);
        if !open {
            return popup;
        }

        let content = div()
            .id("content")
            .role(Role::Dialog)
            .occlude()
            .track_focus(&own_focus)
            .key_context(POPOVER_CONTENT)
            .on_action({
                let toggle = toggle.clone();
                move |_: &Dismiss, window, cx| toggle(false, window, cx)
            })
            .on_mouse_down_out(move |_, window, cx| toggle(false, window, cx))
            .when_some(self.content, |this, content| {
                this.child(content(window, cx))
            });
        popup.content(content)
    }
}

pub(crate) const POPOVER_RADIUS: f32 = 8.;
const POPOVER_RISE: f32 = 6.;

pub(crate) fn popover_surface() -> Div {
    column()
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(CONTROL_BORDER))
        .rounded(px(POPOVER_RADIUS))
        .shadow_lg()
}

#[derive(Clone, Copy)]
pub(crate) struct PopoverMotion {
    progress: f32,
    visible: bool,
}

impl PopoverMotion {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let presence = motion::presence(id.into(), open, motion_transition(), window, cx);
        Self {
            progress: presence.progress,
            visible: presence.visible,
        }
    }

    pub(crate) fn visible(&self) -> bool {
        self.visible
    }

    pub(crate) fn apply(&self, content: impl IntoElement) -> Div {
        self.surface(content.into_any_element(), true)
    }

    fn surface(&self, content: AnyElement, interactive: bool) -> Div {
        div()
            .relative()
            .top(px(-POPOVER_RISE * (1. - self.progress)))
            .opacity(self.progress)
            .child(content)
            .when(!interactive, |d| {
                d.child(
                    div()
                        .id("popover-exit-shield")
                        .absolute()
                        .inset_0()
                        .occlude(),
                )
            })
    }
}

pub(crate) struct AnimatedPopover {
    id: SharedString,
    open: bool,
    motion: PopoverMotion,
}

impl AnimatedPopover {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let id = id.into();
        let motion = PopoverMotion::new(format!("{id}-motion"), open, window, cx);

        Self { id, open, motion }
    }

    pub(crate) fn visible(&self) -> bool {
        self.motion.visible()
    }

    pub(crate) fn open(&self) -> bool {
        self.open
    }

    pub(crate) fn render(self, popover: Popover, content: Option<impl IntoElement>) -> AnyElement {
        let Self { id, open, motion } = self;
        let content = content
            .filter(|_| motion.visible())
            .map(IntoElement::into_any_element);

        let (live, closing) = if open {
            (content, None)
        } else {
            (None, content)
        };

        let popover = popover
            .anchor(Anchor::TopLeft)
            .offset(px(UI_SPACING))
            .open(open)
            .when_some(live, |popover, content| {
                popover.content(move |_, _| motion.surface(content, true))
            });

        Popup::new(SharedString::from(format!("{id}-closing")), popover)
            .flex_shrink_0()
            .min_w_0()
            .anchor(Anchor::TopLeft)
            .offset(px(UI_SPACING))
            .when_some(closing, |popup, content| {
                popup.content(motion.surface(content, false))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{FOCUS_TRAP, FocusTrapElement as _, Popover, TabNavigation as _, init};
    use gpui::{
        Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
        ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div,
        px,
    };

    struct Host {
        trap: FocusHandle,
        inner: [FocusHandle; 2],
        outside: FocusHandle,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let inner = self.inner.clone();
            let trap = self.trap.clone();
            div()
                .size_full()
                .child(
                    div()
                        .id("outside")
                        .debug_selector(|| "outside".into())
                        .size(px(20.))
                        .track_focus(&self.outside.clone().tab_stop(true)),
                )
                .child(
                    Popover::new("popover")
                        .trigger(
                            div()
                                .id("trigger")
                                .debug_selector(|| "trigger".into())
                                .size(px(20.)),
                        )
                        .content(move |_, _| {
                            div()
                                .id("trap")
                                .debug_selector(|| "popover-content".into())
                                .key_context(FOCUS_TRAP)
                                .focus_trap(&trap)
                                .size(px(60.))
                                .child(div().id("a").size(px(10.)).track_focus(&inner[0]))
                                .child(div().id("b").size(px(10.)).track_focus(&inner[1]))
                        }),
                )
        }
    }

    fn host(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
        cx.update(init);
        let (view, cx) = cx.add_window_view(|_, cx| Host {
            trap: cx.focus_handle(),
            inner: [
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ],
            outside: cx.focus_handle(),
        });
        cx.run_until_parked();
        (view, cx)
    }

    fn open(cx: &mut VisualTestContext) {
        let trigger = cx.debug_bounds("trigger").unwrap();
        cx.simulate_click(trigger.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("popover-content").is_some(),
            "opens on click"
        );
    }

    #[gpui::test]
    fn escape_and_outside_clicks_close_it(cx: &mut TestAppContext) {
        let (_, cx) = host(cx);
        open(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("popover-content").is_none(),
            "Escape closes"
        );

        open(cx);
        let outside = cx.debug_bounds("outside").unwrap();
        cx.simulate_click(outside.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("popover-content").is_none(),
            "clicking outside closes"
        );
    }

    #[gpui::test]
    fn tab_wraps_inside_a_focus_trap(cx: &mut TestAppContext) {
        let (view, cx) = host(cx);
        open(cx);
        let [a, b] = view.read_with(cx, |host, _| host.inner.clone());
        cx.update(|window, cx| a.focus(window, cx));
        cx.simulate_keystrokes("tab");
        assert!(cx.update(|window, _| b.is_focused(window)));
        cx.simulate_keystrokes("tab");
        assert!(
            cx.update(|window, _| a.is_focused(window)),
            "wraps to the first stop"
        );
        cx.simulate_keystrokes("shift-tab");
        assert!(
            cx.update(|window, _| b.is_focused(window)),
            "and back to the last"
        );
    }

    struct TabHost {
        stops: [FocusHandle; 2],
    }

    impl Render for TabHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("root")
                .tab_navigation()
                .child(div().id("a").size(px(10.)).track_focus(&self.stops[0]))
                .child(div().id("b").size(px(10.)).track_focus(&self.stops[1]))
        }
    }

    #[gpui::test]
    fn tab_moves_focus_from_the_root(cx: &mut TestAppContext) {
        cx.update(init);
        let (view, cx) = cx.add_window_view(|_, cx| TabHost {
            stops: [
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ],
        });
        cx.run_until_parked();
        let [a, b] = view.read_with(cx, |host, _| host.stops.clone());
        cx.update(|window, cx| a.focus(window, cx));
        cx.simulate_keystrokes("tab");
        assert!(cx.update(|window, _| b.is_focused(window)));
        cx.simulate_keystrokes("shift-tab");
        assert!(cx.update(|window, _| a.is_focused(window)));
    }
}
