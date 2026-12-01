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
