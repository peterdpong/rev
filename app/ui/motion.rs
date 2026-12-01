//! Value transitions for render-time animation: a transition remembers where it
//! was heading, and when its target changes it starts again from the value it
//! had reached.
use gpui::{App, ElementId, SharedString, Window};
use std::{rc::Rc, sync::Arc, time::Duration, time::Instant};

/// How long a transition takes and how it eases.
#[derive(Clone)]
pub(crate) struct Transition {
    duration: Duration,
    easing: Rc<dyn Fn(f32) -> f32>,
}

impl Transition {
    pub(crate) fn new(duration: Duration) -> Self {
        Self {
            duration,
            easing: Rc::new(|t: f32| 1. - (1. - t).powi(3)),
        }
    }

    pub(crate) fn ease(mut self, easing: impl Fn(f32) -> f32 + 'static) -> Self {
        self.easing = Rc::new(easing);
        self
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MotionStatus {
    /// The value has never moved.
    Idle,
    Running,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MotionValue {
    pub value: f32,
    pub status: MotionStatus,
}

struct State {
    from: f32,
    target: f32,
    /// Where the current run would have started had it not been interrupted, so
    /// sending it back there counts as a reversal.
    origin: f32,
    started_at: Instant,
    duration: Duration,
    easing: Rc<dyn Fn(f32) -> f32>,
}

impl State {
    fn sample(&self, now: Instant) -> (f32, MotionStatus) {
        if self.from == self.target {
            return (self.target, MotionStatus::Idle);
        }
        let elapsed = now.saturating_duration_since(self.started_at);
        if self.duration.is_zero() || elapsed >= self.duration {
            return (self.target, MotionStatus::Finished);
        }
        let progress = (self.easing)(elapsed.as_secs_f32() / self.duration.as_secs_f32());
        (
            self.from + (self.target - self.from) * progress,
            MotionStatus::Running,
        )
    }
}

/// Identifies a transition's state within the current view: an element id, or
/// an element id and a channel name for elements with several transitions.
pub(crate) struct TransitionId(ElementId);

impl From<&'static str> for TransitionId {
    fn from(id: &'static str) -> Self {
        Self(id.into())
    }
}

impl From<SharedString> for TransitionId {
    fn from(id: SharedString) -> Self {
        Self(id.into())
    }
}

impl From<String> for TransitionId {
    fn from(id: String) -> Self {
        Self(id.into())
    }
}

impl<I: Into<ElementId>> From<(I, &'static str)> for TransitionId {
    fn from((id, channel): (I, &'static str)) -> Self {
        Self(ElementId::NamedChild(Arc::new(id.into()), channel.into()))
    }
}

/// The current value of the transition `id` towards `target`.
pub(crate) fn transition(
    id: impl Into<TransitionId>,
    target: f32,
    policy: Transition,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition_with_status(id, target, policy, window, cx).value
}

/// Like [`transition`], with whether the value is still moving. Requests
/// another frame while it is.
pub(crate) fn transition_with_status(
    id: impl Into<TransitionId>,
    target: f32,
    policy: Transition,
    window: &mut Window,
    cx: &mut App,
) -> MotionValue {
    let id = ElementId::NamedChild(Arc::new(id.into().0), "ui-transition".into());
    let now = cx.background_executor().now();
    let state = window.use_keyed_state(id, cx, |_, _| State {
        from: target,
        target,
        origin: target,
        started_at: now,
        duration: policy.duration,
        easing: policy.easing.clone(),
    });

    let reduce_motion = cx.reduce_motion();
    let value = state.update(cx, |state, _| {
        let (current, status) = state.sample(now);
        if state.target == target {
            return MotionValue {
                value: current,
                status,
            };
        }
        // Reversing a running transition takes as long as it has run so far.
        let reversing = status == MotionStatus::Running && target == state.origin;
        let duration = if reduce_motion {
            Duration::ZERO
        } else if reversing {
            let span = (state.target - state.from).abs();
            let travelled = if span > 0. {
                ((current - state.from).abs() / span).clamp(0., 1.)
            } else {
                1.
            };
            policy.duration.mul_f32(travelled)
        } else {
            policy.duration
        };
        state.origin = if reversing { state.target } else { current };
        state.from = current;
        state.target = target;
        state.started_at = now;
        state.duration = duration;
        state.easing = policy.easing.clone();
        let (value, status) = state.sample(now);
        MotionValue { value, status }
    });
    if value.status == MotionStatus::Running {
        window.request_animation_frame();
    }
    value
}

/// Progress of something appearing (towards 1) or leaving (towards 0), and
/// whether it should still be drawn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Presence {
    pub progress: f32,
    pub visible: bool,
}

pub(crate) fn presence(
    id: impl Into<TransitionId>,
    present: bool,
    policy: Transition,
    window: &mut Window,
    cx: &mut App,
) -> Presence {
    let progress = transition(id, if present { 1. } else { 0. }, policy, window, cx);
    Presence {
        progress,
        visible: present || progress > 0.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, IntoElement, Render, TestAppContext, VisualTestContext, div};
    use std::{cell::Cell, rc::Rc};

    struct Host {
        target: f32,
        seen: Rc<Cell<MotionValue>>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let policy = Transition::new(Duration::from_millis(100)).ease(|t| t);
            self.seen.set(transition_with_status(
                "value",
                self.target,
                policy,
                window,
                cx,
            ));
            div()
        }
    }

    #[gpui::test]
    fn moves_to_a_new_target_and_settles(cx: &mut TestAppContext) {
        let seen = Rc::new(Cell::new(MotionValue {
            value: -1.,
            status: MotionStatus::Idle,
        }));
        let (view, cx) = cx.add_window_view({
            let seen = seen.clone();
            |_, _| Host { target: 0., seen }
        });
        let draw = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                window.refresh();
                _ = window.draw(cx);
            })
        };
        draw(cx);
        assert_eq!(seen.get().status, MotionStatus::Idle);

        view.update(cx, |host, _| host.target = 1.);
        draw(cx);
        assert_eq!(seen.get().status, MotionStatus::Running);
        assert_eq!(seen.get().value, 0.);

        cx.executor().advance_clock(Duration::from_millis(50));
        draw(cx);
        assert!((seen.get().value - 0.5).abs() < 0.01);

        cx.executor().advance_clock(Duration::from_millis(60));
        draw(cx);
        assert_eq!(seen.get().value, 1.);
        assert_eq!(seen.get().status, MotionStatus::Finished);
    }
}
