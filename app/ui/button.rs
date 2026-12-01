//! An unstyled, accessible button: a focusable `div` with a button role that
//! activates on click, Return and Space, plus selected and disabled styles.
//! Callers supply every visual through GPUI's `Styled` API.
use gpui::prelude::*;
use gpui::{
    AbsoluteLength, AnyElement, App, Bounds, ClickEvent, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, Interactivity, LayoutId, MouseButton, Pixels, Role, SharedString, Stateful,
    StyleRefinement, Window, accesskit, div, relative,
};
use smallvec::SmallVec;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct Button {
    id: ElementId,
    base: Stateful<Div>,
    style: StyleRefinement,
    styles: ButtonStyles,
    selected: bool,
    disabled: bool,
    hover_style: Option<StyleRefinement>,
    active_style: Option<StyleRefinement>,
    children: SmallVec<[AnyElement; 2]>,
    on_click: Option<ClickHandler>,
    label: Option<SharedString>,
    role: Role,
}

/// Style refinements applied while the button is selected or disabled.
#[derive(Default)]
pub(crate) struct ButtonStyles {
    selected: StyleRefinement,
    disabled: StyleRefinement,
}

impl ButtonStyles {
    pub(crate) fn selected(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.selected = f(self.selected);
        self
    }

    pub(crate) fn disabled(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.disabled = f(self.disabled);
        self
    }
}

impl Button {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: div().id(id.clone()),
            id,
            style: StyleRefinement::default(),
            styles: ButtonStyles::default(),
            selected: false,
            disabled: false,
            hover_style: None,
            active_style: None,
            children: SmallVec::new(),
            on_click: None,
            label: None,
            role: Role::Button,
        }
    }

    /// A disabled button ignores pointer and keyboard activation, drops its
    /// hover and active styles, and leaves the tab order. If it holds focus when
    /// it becomes disabled, it keeps it so Tab can still leave.
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub(crate) fn styles(mut self, f: impl FnOnce(ButtonStyles) -> ButtonStyles) -> Self {
        self.styles = f(self.styles);
        self
    }

    pub(crate) fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Overrides the default [`Role::Button`].
    pub(crate) fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl InteractiveElement for Button {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }

    fn hover(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.hover_style = Some(f(StyleRefinement::default()));
        self
    }
}

impl StatefulInteractiveElement for Button {
    fn active(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.active_style = Some(f(StyleRefinement::default()));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let disabled = self.disabled;
        let mut style = self.style;
        if self.selected {
            style.refine(&self.styles.selected);
        }
        if disabled {
            style.refine(&self.styles.disabled);
        }

        #[cfg(test)]
        let border = {
            let width = |edge: Option<AbsoluteLength>| match edge {
                Some(AbsoluteLength::Pixels(px)) => px,
                _ => gpui::px(0.),
            };
            let edges = &style.border_widths;
            gpui::Edges {
                top: width(edges.top),
                right: width(edges.right),
                bottom: width(edges.bottom),
                left: width(edges.left),
            }
        };
        let mut base = self
            .base
            // Center the label, and make the text box exactly the font size so
            // the caller's height and padding alone size the button.
            .flex()
            .items_center()
            .justify_center()
            .line_height(relative(1.))
            .role(self.role)
            .when_some(self.label, |this, label| {
                #[cfg(test)]
                let this = this.child(crate::ui::test::label_marker(&label, border));
                this.aria_label(label)
            })
            .when(!disabled || focus_handle.is_focused(window), |this| {
                this.track_focus(&focus_handle.tab_stop(!disabled))
            })
            .when(disabled, |this| {
                // Keep the press from reaching a clickable parent.
                this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .when_some(self.on_click.filter(|_| !disabled), |this, on_click| {
                this.on_click(on_click)
            })
            .when_some(self.hover_style.filter(|_| !disabled), |this, style| {
                this.hover(|_| style)
            })
            .when_some(self.active_style.filter(|_| !disabled), |this, style| {
                this.active(|_| style)
            })
            .children(self.children);
        base.style().refine(&style);
        Disabled {
            inner: base,
            disabled,
        }
    }
}

/// Marks the wrapped element's accessibility node disabled. GPUI has no
/// `aria_disabled`, so a disabled control would otherwise be announced as one
/// that accepts input.
struct Disabled<E> {
    inner: E,
    disabled: bool,
}

impl<E: Element> Element for Disabled<E> {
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
        if self.disabled {
            node.set_disabled();
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, px};
    use std::{cell::Cell, rc::Rc};

    struct Host {
        disabled: bool,
        clicks: Rc<Cell<usize>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            div().size_full().child(
                Button::new("button")
                    .debug_selector(|| "button".into())
                    .size(px(40.))
                    .disabled(self.disabled)
                    .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
            )
        }
    }

    #[gpui::test]
    fn clicks_activate_only_while_enabled(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let (view, cx) = cx.add_window_view({
            let clicks = clicks.clone();
            |_, _| Host {
                disabled: false,
                clicks,
            }
        });
        cx.run_until_parked();
        let bounds = cx.debug_bounds("button").unwrap();
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        assert_eq!(clicks.get(), 1);

        view.update(cx, |host, cx| {
            host.disabled = true;
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        assert_eq!(clicks.get(), 1);
    }
}
