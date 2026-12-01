//! Lets tests find elements by their GPUI element id. `.test_support()` wraps an
//! element with an id; in test builds the wrapper records the element's id path
//! and bounds each frame, and `ui::test::TestWindowExt` queries them. Outside
//! tests it only forwards to the element.
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, Interactivity, LayoutId, ParentElement, Pixels, Role,
    StatefulInteractiveElement, StyleRefinement, Styled, Window, accesskit,
};

pub(crate) trait ObserveExt: Element + Sized {
    fn test_support(self) -> Observed<Self> {
        Observed { inner: self }
    }
}

impl<E: Element> ObserveExt for E {}

pub(crate) struct Observed<E> {
    inner: E,
}

impl<E: Element> Element for Observed<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        #[cfg(test)]
        if let Some(id) = id {
            registry::record(id, bounds, window);
        }
        self.inner
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx)
    }

    fn a11y_role(&self) -> Option<Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}

impl<E: Styled> Styled for Observed<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl<E: InteractiveElement> InteractiveElement for Observed<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl<E: StatefulInteractiveElement> StatefulInteractiveElement for Observed<E> {}

impl<E: ParentElement> ParentElement for Observed<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

#[cfg(test)]
pub(crate) mod registry {
    use gpui::{Bounds, GlobalElementId, Pixels, Window, WindowId};
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
        rc::{Rc, Weak},
    };

    type Entries = HashMap<GlobalElementId, Weak<Cell<Bounds<Pixels>>>>;

    thread_local! {
        static REGISTRY: RefCell<HashMap<WindowId, Entries>> = RefCell::default();
    }

    /// Records `id`'s bounds. The record lives in the element's state, which
    /// GPUI drops once a frame no longer draws the element, so queries only see
    /// elements of the last drawn frame.
    pub(super) fn record(id: &GlobalElementId, bounds: Bounds<Pixels>, window: &mut Window) {
        let window_id = window.window_handle().window_id();
        window.with_element_state::<Rc<Cell<Bounds<Pixels>>>, _>(id, |state, _| {
            let state = state.unwrap_or_default();
            state.set(bounds);
            REGISTRY.with(|registry| {
                registry
                    .borrow_mut()
                    .entry(window_id)
                    .or_default()
                    .insert(id.clone(), Rc::downgrade(&state));
            });
            ((), state)
        });
    }

    /// The id paths of every drawn, observed element.
    pub(crate) fn paths(window: &Window) -> Vec<GlobalElementId> {
        let window_id = window.window_handle().window_id();
        REGISTRY.with(|registry| {
            registry
                .borrow()
                .get(&window_id)
                .map_or_else(Vec::new, |entries| {
                    entries
                        .iter()
                        .filter(|(_, entry)| entry.strong_count() > 0)
                        .map(|(path, _)| path.clone())
                        .collect()
                })
        })
    }

    /// Every drawn element whose path starts with `scope` and ends with `id`,
    /// top to bottom, then left to right.
    pub(crate) fn find_all(
        window: &Window,
        scope: &[gpui::ElementId],
        id: &gpui::ElementId,
    ) -> Vec<(GlobalElementId, Bounds<Pixels>)> {
        let window_id = window.window_handle().window_id();
        let mut matches: Vec<_> = REGISTRY.with(|registry| {
            let mut registry = registry.borrow_mut();
            let Some(entries) = registry.get_mut(&window_id) else {
                return Vec::new();
            };
            entries.retain(|_, entry| entry.strong_count() > 0);
            entries
                .iter()
                .filter(|(path, _)| {
                    path.len() > scope.len() && path.starts_with(scope) && path.last() == Some(id)
                })
                .filter_map(|(path, entry)| Some((path.clone(), entry.upgrade()?.get())))
                .collect()
        });
        matches.sort_by(|a, b| {
            (a.1.origin.y, a.1.origin.x)
                .partial_cmp(&(b.1.origin.y, b.1.origin.x))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        matches
    }
}
