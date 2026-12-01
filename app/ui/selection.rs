//! The window's text selection. Only the diff's code is selectable; it
//! registers here so other views can clear its selection, for example when
//! they take focus or change what's shown.
use gpui::{App, Global, Window, WindowId};

type Clear = Box<dyn Fn(&mut App) -> bool>;

#[derive(Default)]
struct Selections(Vec<(WindowId, Clear)>);

impl Global for Selections {}

/// Registers something with a text selection in `window`. `clear` clears it
/// and returns false once its owner is gone, which unregisters it.
pub(crate) fn register(window: WindowId, cx: &mut App, clear: impl Fn(&mut App) -> bool + 'static) {
    cx.default_global::<Selections>()
        .0
        .push((window, Box::new(clear)));
}

/// Clears every text selection in the window.
pub(crate) fn clear_text_selection(window: &mut Window, cx: &mut App) {
    let window = window.window_handle().window_id();
    let Some(selections) = cx.try_global::<Selections>() else {
        return;
    };
    let _ = selections;
    let mut entries = std::mem::take(&mut cx.global_mut::<Selections>().0);
    entries.retain(|(id, clear)| *id != window || clear(cx));
    let selections = &mut cx.global_mut::<Selections>().0;
    entries.append(selections);
    *selections = entries;
}
