//! Overlay scrollbars: a thin thumb over the edge of a scrolled area. It shows
//! while the content scrolls or the pointer is over it, then fades. Dragging the
//! thumb scrolls; clicking the track jumps there.
use gpui::prelude::*;
use gpui::*;
use std::time::{Duration, Instant};

/// How long the thumb stays after the content last moved.
const IDLE: Duration = Duration::from_millis(1200);
const FADE: Duration = Duration::from_millis(250);
/// The hit area along the edge; the thumb is inset within it.
const TRACK_WIDTH: f32 = 10.;
const THUMB_INSET: f32 = 2.;
const MIN_THUMB: f32 = 24.;

/// Something that scrolls along one axis. Offsets are positive distances.
pub(crate) trait ScrollSource: 'static {
    fn offset(&self, axis: Axis) -> Pixels;
    fn max_offset(&self, axis: Axis) -> Pixels;
    fn viewport(&self, axis: Axis) -> Pixels;
    fn set_offset(&self, axis: Axis, offset: Pixels);
    fn drag_started(&self) {}
    fn drag_ended(&self) {}
}

fn along(point: Point<Pixels>, axis: Axis) -> Pixels {
    match axis {
        Axis::Vertical => point.y,
        Axis::Horizontal => point.x,
    }
}

fn size_along(size: Size<Pixels>, axis: Axis) -> Pixels {
    match axis {
        Axis::Vertical => size.height,
        Axis::Horizontal => size.width,
    }
}

impl ScrollSource for ListState {
    fn offset(&self, axis: Axis) -> Pixels {
        -along(self.scroll_px_offset_for_scrollbar(), axis)
    }

    fn max_offset(&self, axis: Axis) -> Pixels {
        along(self.max_offset_for_scrollbar(), axis)
    }

    fn viewport(&self, axis: Axis) -> Pixels {
        size_along(self.viewport_bounds().size, axis)
    }

    fn set_offset(&self, _: Axis, offset: Pixels) {
        self.set_offset_from_scrollbar(point(px(0.), -offset));
    }

    fn drag_started(&self) {
        self.scrollbar_drag_started();
    }

    fn drag_ended(&self) {
        self.scrollbar_drag_ended();
    }
}

impl ScrollSource for ScrollHandle {
    fn offset(&self, axis: Axis) -> Pixels {
        -along(ScrollHandle::offset(self), axis)
    }

    fn max_offset(&self, axis: Axis) -> Pixels {
        along(ScrollHandle::max_offset(self), axis)
    }

    fn viewport(&self, axis: Axis) -> Pixels {
        size_along(self.bounds().size, axis)
    }

    fn set_offset(&self, axis: Axis, offset: Pixels) {
        let mut current = ScrollHandle::offset(self);
        match axis {
            Axis::Vertical => current.y = -offset,
            Axis::Horizontal => current.x = -offset,
        }
        ScrollHandle::set_offset(self, current);
    }
}

#[derive(IntoElement)]
pub(crate) struct Scrollbar {
    id: ElementId,
    axis: Axis,
    source: std::rc::Rc<dyn ScrollSource>,
}

impl Scrollbar {
    pub(crate) fn vertical(id: impl Into<ElementId>, source: &(impl ScrollSource + Clone)) -> Self {
        Self {
            id: id.into(),
            axis: Axis::Vertical,
            source: std::rc::Rc::new(source.clone()),
        }
    }

    pub(crate) fn horizontal(
        id: impl Into<ElementId>,
        source: &(impl ScrollSource + Clone),
    ) -> Self {
        Self {
            id: id.into(),
            axis: Axis::Horizontal,
            source: std::rc::Rc::new(source.clone()),
        }
    }
}

struct ScrollbarState {
    last_offset: Pixels,
    last_activity: Option<Instant>,
    hovered: bool,
    /// Where on the thumb the pointer grabbed it, while dragging.
    grab: Option<Pixels>,
}

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let axis = self.axis;
        let source = self.source;
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| ScrollbarState {
            last_offset: px(0.),
            last_activity: None,
            hovered: false,
            grab: None,
        });
        let now = cx.background_executor().now();
        let offset = source.offset(axis);
        let max = source.max_offset(axis);
        let viewport = source.viewport(axis);
        let (hovered, dragging, idle_for) = state.update(cx, |state, _| {
            if state.last_offset != offset {
                state.last_offset = offset;
                state.last_activity = Some(now);
            }
            (
                state.hovered,
                state.grab.is_some(),
                state
                    .last_activity
                    .map(|at| now.saturating_duration_since(at)),
            )
        });
        if max <= px(0.) || viewport <= px(0.) {
            return div().id(self.id).into_any_element();
        }

        let opacity = if hovered || dragging {
            1.
        } else {
            match idle_for {
                Some(idle) if idle < IDLE => 1.,
                Some(idle) if idle < IDLE + FADE => {
                    1. - (idle - IDLE).as_secs_f32() / FADE.as_secs_f32()
                }
                _ => 0.,
            }
        };
        if opacity > 0. && !(hovered || dragging) {
            window.request_animation_frame();
        }

        // The track spans the viewport; the thumb's share of it is the
        // viewport's share of the content.
        let track = viewport - px(THUMB_INSET * 2.);
        let thumb = (track * (viewport / (viewport + max)))
            .max(px(MIN_THUMB))
            .min(track);
        let travel = track - thumb;
        let thumb_start = px(THUMB_INSET) + travel * (offset / max).clamp(0., 1.);
        let offset_for = move |thumb_start: Pixels| {
            if travel <= px(0.) {
                px(0.)
            } else {
                max * ((thumb_start - px(THUMB_INSET)) / travel).clamp(0., 1.)
            }
        };

        let thumb_color = if hovered || dragging {
            rgba(0x777777ff)
        } else {
            rgba(0x77777788)
        };
        let thumb_element = div()
            .absolute()
            .rounded_full()
            .bg(thumb_color)
            .map(|d| match axis {
                Axis::Vertical => d
                    .top(thumb_start)
                    .h(thumb)
                    .left(px(THUMB_INSET))
                    .right(px(THUMB_INSET)),
                Axis::Horizontal => d
                    .left(thumb_start)
                    .w(thumb)
                    .top(px(THUMB_INSET))
                    .bottom(px(THUMB_INSET)),
            });

        // While dragging, follow the pointer anywhere in the window.
        let track_bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let drag_listener = {
            let state = state.clone();
            let source = source.clone();
            let measured = track_bounds.clone();
            canvas(
                move |bounds, _, _| {
                    measured.set(bounds);
                    bounds
                },
                move |track_bounds, _, window, _| {
                    if !dragging {
                        return;
                    }
                    let origin = along(track_bounds.origin, axis);
                    window.on_mouse_event({
                        let state = state.clone();
                        let source = source.clone();
                        move |event: &MouseMoveEvent, phase, window, cx| {
                            if !phase.bubble() {
                                return;
                            }
                            let Some(grab) = state.read(cx).grab else {
                                return;
                            };
                            let start = along(event.position, axis) - origin - grab;
                            source.set_offset(axis, offset_for(start));
                            window.refresh();
                        }
                    });
                    window.on_mouse_event({
                        let state = state.clone();
                        let source = source.clone();
                        move |_: &MouseUpEvent, phase, window, cx| {
                            if phase.bubble() && state.read(cx).grab.is_some() {
                                let now = cx.background_executor().now();
                                state.update(cx, |state, _| {
                                    state.grab = None;
                                    state.last_activity = Some(now);
                                });
                                source.drag_ended();
                                window.refresh();
                            }
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        };

        div()
            .id(self.id)
            .absolute()
            .map(|d| match axis {
                Axis::Vertical => d.top_0().right_0().bottom_0().w(px(TRACK_WIDTH)),
                Axis::Horizontal => d.left_0().right_0().bottom_0().h(px(TRACK_WIDTH)),
            })
            .opacity(opacity)
            .when(opacity > 0., |d| d.occlude())
            .on_hover({
                let state = state.clone();
                move |hovered, window, cx| {
                    state.update(cx, |state, _| state.hovered = *hovered);
                    window.refresh();
                }
            })
            .on_mouse_down(MouseButton::Left, {
                let state = state.clone();
                let source = source.clone();
                move |event, window, cx| {
                    cx.stop_propagation();
                    let bounds = track_bounds.get();
                    let local = along(event.position, axis) - along(bounds.origin, axis);
                    // Pressing the track first centres the thumb under the pointer.
                    let grab = if local >= thumb_start && local < thumb_start + thumb {
                        local - thumb_start
                    } else {
                        let grab = thumb / 2.;
                        source.set_offset(axis, offset_for(local - grab));
                        grab
                    };
                    state.update(cx, |state, _| state.grab = Some(grab));
                    source.drag_started();
                    window.refresh();
                }
            })
            .child(thumb_element)
            .child(drag_listener)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Scrollbar;
    use gpui::{
        Context, IntoElement, Modifiers, MouseButton, Render, ScrollHandle, TestAppContext, Window,
        div, point, prelude::*, px,
    };

    struct Host {
        scroll: ScrollHandle,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .size(px(100.))
                .child(
                    div()
                        .id("content")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(div().h(px(400.)).w_full()),
                )
                .child(
                    div()
                        .debug_selector(|| "scrollbar".into())
                        .absolute()
                        .inset_0()
                        .child(Scrollbar::vertical("scrollbar", &self.scroll)),
                )
        }
    }

    #[gpui::test]
    fn dragging_the_thumb_scrolls(cx: &mut TestAppContext) {
        let scroll = ScrollHandle::new();
        let (_, cx) = cx.add_window_view({
            let scroll = scroll.clone();
            |_, _| Host { scroll }
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            _ = window.draw(cx);
        });
        assert_eq!(scroll.max_offset().y, px(300.));

        // The thumb is a quarter of the 96 px track, at the top.
        let edge = px(95.);
        cx.simulate_mouse_move(point(edge, px(10.)), None, Modifiers::default());
        cx.simulate_mouse_down(
            point(edge, px(10.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.simulate_mouse_move(
            point(edge, px(10.) + px(36.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.simulate_mouse_up(
            point(edge, px(46.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        // 36 px of the 72 px the thumb can travel is half of the 300 px content.
        assert!(
            (scroll.offset().y + px(150.)).abs() < px(1.),
            "{:?}",
            scroll.offset()
        );
    }
}
