//! Test helpers: find elements by debug selector or by accessible label.
use gpui::{Bounds, Div, Edges, Pixels, Styled as _, VisualTestContext, div, prelude::*};

/// An invisible element covering its parent, border included, findable by the
/// parent's accessible label. Buttons add one in test builds.
pub(crate) fn label_marker(label: &str, border: Edges<Pixels>) -> Div {
    let selector = selector(label);
    div()
        .absolute()
        .top(-border.top)
        .right(-border.right)
        .bottom(-border.bottom)
        .left(-border.left)
        .debug_selector(move || selector.to_string())
}

fn selector(label: &str) -> &'static str {
    Box::leak(format!("label:{label}").into_boxed_str())
}

/// The bounds of the button labelled `label` in the last drawn frame.
pub(crate) fn label_bounds(cx: &mut VisualTestContext, label: &str) -> Bounds<Pixels> {
    cx.debug_bounds(selector(label))
        .unwrap_or_else(|| panic!("no element labelled {label:?}"))
}

/// An element drawn in the last frame, found by [`TestWindowExt`].
#[derive(Clone, Debug)]
pub(crate) struct Found {
    path: gpui::GlobalElementId,
    bounds: Bounds<Pixels>,
}

impl Found {
    pub(crate) fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }
}

fn find_all_in(
    window: &gpui::Window,
    scope: &[gpui::ElementId],
    id: &gpui::ElementId,
) -> Vec<Found> {
    crate::ui::observe::registry::find_all(window, scope, id)
        .into_iter()
        .map(|(path, bounds)| Found { path, bounds })
        .collect()
}

fn find_in(window: &gpui::Window, scope: &[gpui::ElementId], id: &gpui::ElementId) -> Found {
    let mut matches = find_all_in(window, scope, id);
    assert!(
        matches.len() <= 1,
        "ambiguous element id {id:?}; use within(..). Matches: {:?}",
        matches.iter().map(|found| &found.path).collect::<Vec<_>>()
    );
    matches.pop().unwrap_or_else(|| {
        panic!("no drawn element {id:?} under {scope:?}; is it .test_support()?")
    })
}

fn mouse(window: &mut gpui::Window, event: gpui::PlatformInput, cx: &mut gpui::App) {
    window.dispatch_event(event, cx);
    window.render_frame(cx);
}

fn move_to(
    window: &mut gpui::Window,
    position: gpui::Point<Pixels>,
    pressed_button: Option<gpui::MouseButton>,
    cx: &mut gpui::App,
) {
    mouse(
        window,
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            pressed_button,
            modifiers: gpui::Modifiers::default(),
        }),
        cx,
    );
}

fn press(window: &mut gpui::Window, position: gpui::Point<Pixels>, down: bool, cx: &mut gpui::App) {
    let event = if down {
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: gpui::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        })
    } else {
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: gpui::Modifiers::default(),
            click_count: 1,
        })
    };
    mouse(window, event, cx);
}

/// Queries and pointer gestures on elements marked with `.test_support()`.
/// Every gesture step draws a frame.
pub(crate) trait TestWindowExt {
    /// The one drawn element with this id; panics if there are none or several.
    fn find(&self, id: impl Into<gpui::ElementId>) -> Found;
    /// Every drawn element with this id, top to bottom, then left to right.
    fn find_all(&self, id: impl Into<gpui::ElementId>) -> Vec<Found>;
    /// Narrows queries and gestures to the descendants of one element.
    fn within(&mut self, id: impl Into<gpui::ElementId>) -> Scoped<'_>;
    fn render_frame(&mut self, cx: &mut gpui::App);
    fn click(&mut self, id: impl Into<gpui::ElementId>, cx: &mut gpui::App);
    /// Presses at `from`, moves to `to` in steps with the button held, and releases.
    fn drag(&mut self, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut gpui::App);
}

pub(crate) struct Scoped<'a> {
    window: &'a mut gpui::Window,
    scope: Vec<gpui::ElementId>,
}

impl Scoped<'_> {
    pub(crate) fn hover(&mut self, id: impl Into<gpui::ElementId>, cx: &mut gpui::App) {
        let target = find_in(self.window, &self.scope, &id.into());
        move_to(self.window, target.bounds.center(), None, cx);
    }
}

impl TestWindowExt for gpui::Window {
    fn find(&self, id: impl Into<gpui::ElementId>) -> Found {
        find_in(self, &[], &id.into())
    }

    fn find_all(&self, id: impl Into<gpui::ElementId>) -> Vec<Found> {
        find_all_in(self, &[], &id.into())
    }

    fn within(&mut self, id: impl Into<gpui::ElementId>) -> Scoped<'_> {
        // The scope element needn't be observed itself: take it from the path of
        // any observed descendant.
        let id = id.into();
        let mut scopes = crate::ui::observe::registry::paths(self)
            .into_iter()
            .filter_map(|path| {
                let end = path.iter().position(|part| *part == id)?;
                Some(path[..=end].to_vec())
            })
            .collect::<Vec<_>>();
        scopes.sort_by_key(|scope| format!("{scope:?}"));
        scopes.dedup();
        assert!(scopes.len() == 1, "{} scopes match {id:?}", scopes.len());
        Scoped {
            window: self,
            scope: scopes.pop().unwrap(),
        }
    }

    fn render_frame(&mut self, cx: &mut gpui::App) {
        self.refresh();
        self.draw(cx).clear(cx);
    }

    fn click(&mut self, id: impl Into<gpui::ElementId>, cx: &mut gpui::App) {
        let center = find_in(self, &[], &id.into()).bounds.center();
        move_to(self, center, None, cx);
        press(self, center, true, cx);
        press(self, center, false, cx);
    }

    fn drag(&mut self, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut gpui::App) {
        self.render_frame(cx);
        move_to(self, from, None, cx);
        press(self, from, true, cx);
        for step in 1..=8 {
            let fraction = step as f32 / 8.;
            let position = gpui::point(
                from.x + (to.x - from.x) * fraction,
                from.y + (to.y - from.y) * fraction,
            );
            move_to(self, position, Some(gpui::MouseButton::Left), cx);
        }
        press(self, to, false, cx);
    }
}
