//! Markdown rendering for PR descriptions, backed by gpui_kit's `TextView`.

use gpui::*;
use gpui_kit::component::text::{TextView, TextViewStyle};

pub(crate) fn markdown(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
    paragraph_gap: Rems,
) -> impl IntoElement {
    TextView::markdown(id, source).style(TextViewStyle::default().paragraph_gap(paragraph_gap))
}
