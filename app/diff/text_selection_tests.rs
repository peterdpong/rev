use gpui::{
    AppContext as _, Context, Entity, IntoElement, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement as _, PlatformInput, Render, Styled as _, TestAppContext,
    VisualTestContext, Window, div, point, px,
};

use super::{Diff, DiffState, document::fixture};
use crate::ui::test::TestWindowExt as _;

struct Host {
    state: Entity<DiffState>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(400.))
            .h(px(200.))
            .child(Diff::new(&self.state).size_full().header_visible(false))
    }
}

fn setup(cx: &mut TestAppContext) -> (Entity<DiffState>, &mut VisualTestContext) {
    cx.update(super::test_init);
    let state = cx.new(|cx| {
        DiffState::new(
            [fixture::document(
                None,
                Some(("review.txt", "one\ntwo words\nthree\nfour\n")),
            )],
            cx,
        )
    });
    let (_, cx) = cx.add_window_view({
        let state = state.clone();
        move |_, _| Host { state }
    });
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
    }
    (state, cx)
}

fn click(
    window: &mut Window,
    position: gpui::Point<gpui::Pixels>,
    count: usize,
    shift: bool,
    cx: &mut gpui::App,
) {
    let modifiers = Modifiers {
        shift,
        ..Modifiers::default()
    };
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: count,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: count,
        }),
        cx,
    );
    window.render_frame(cx);
}

#[gpui::test]
fn dragging_over_code_selects_and_copies_source(cx: &mut TestAppContext) {
    let (state, cx) = setup(cx);
    cx.update(|window, cx| {
        let rows = window.find_all("source");
        let start = rows[0].bounds();
        let end = rows[2].bounds();
        window.drag(
            point(start.left() + px(1.), start.center().y),
            point(end.right() - px(1.), end.center().y),
            cx,
        );
        assert_eq!(state.read(cx).selected_text(), "one\ntwo words\nthree");
        assert!(!state.read(cx).is_selecting_text());
        assert!(state.read(cx).selected_lines().is_none());
    });
}

#[gpui::test]
fn double_click_selects_a_word_and_shift_click_extends(cx: &mut TestAppContext) {
    let (state, cx) = setup(cx);
    cx.update(|window, cx| {
        let rows = window.find_all("source");
        let two = rows[1].bounds();
        click(
            window,
            point(two.left() + px(2.), two.center().y),
            2,
            false,
            cx,
        );
        assert_eq!(state.read(cx).selected_text(), "two");

        let four = rows[3].bounds();
        click(
            window,
            point(four.right() - px(1.), four.center().y),
            1,
            true,
            cx,
        );
        assert_eq!(state.read(cx).selected_text(), "two words\nthree\nfour");

        crate::ui::selection::clear_text_selection(window, cx);
        assert_eq!(state.read(cx).selected_text(), "");
    });
}
