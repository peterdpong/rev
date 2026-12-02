//! Window-wide text selection, owned by gpui_kit's base layer. The diff registers its
//! text with it; app views only need to drop the current selection.

use gpui::*;

/// Clears any text selection in `window`, so a following Copy doesn't use stale text.
pub(crate) fn clear_text_selection(window: &mut Window, cx: &mut App) {
    gpui_kit::base::TextSelection::clear(window, cx);
}
