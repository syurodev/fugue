use std::rc::Rc;

use gpui::{div, Context, Entity, TestAppContext, VisualTestContext};

use super::*;

struct Host {
    text: Option<CodeText>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(gpui::px(600.0)).children(self.text.as_ref().map(|text| text.view("file")))
    }
}

fn frame(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

fn file() -> String {
    (0..3000).map(|n| format!("line {n}\n")).collect()
}

/// Where the view truly is, in the editor's own rows.
fn top(host: &Entity<Host>, cx: &mut VisualTestContext) -> u32 {
    host.read_with(cx, |host, cx| {
        let state = host.text.as_ref().unwrap().state.read(cx);
        (-f32::from(state.scroll_offset().y) / f32::from(state.line_height().unwrap())).round() as u32
    })
}

fn open(font: f32, line: u32, cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
        gpui_component::Theme::global_mut(cx).mono_font_size = gpui::px(font);
    });
    let (host, cx) = cx.add_window_view(|_, _| Host { text: None });
    host.update_in(cx, |host, window, cx| host.text = Some(CodeText::new("rust", &file(), line, window, cx)));
    frame(cx);
    (host, cx)
}

#[gpui::test]
fn a_line_that_is_opened_again_and_again_stays_the_same_line(cx: &mut TestAppContext) {
    // The sizes of 100 %, 110 % and 175 %: none is a whole number of pixels once taken one and a half times.
    for font in [13.0, 14.3, 22.75] {
        let mut line = 1000;
        for _ in 0..4 {
            let (host, window) = open(font, line, cx);
            line = host.read_with(window, |host, cx| host.text.as_ref().unwrap().first_line(cx).unwrap());
            assert_eq!((line, top(&host, window)), (1000, 1000), "at {font}");
        }
    }
}

#[gpui::test]
fn a_new_text_keeps_the_sideways_place(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 10, cx);
    let wide: String = (0..100).map(|_| format!("{}\n", "x".repeat(400))).collect();
    host.update_in(cx, |host, window, cx| host.text.as_ref().unwrap().set(&wide, 10, window, cx));
    frame(cx);
    host.update_in(cx, |host, _, cx| {
        let state = host.text.as_ref().unwrap().state.clone();
        state.update(cx, |state, cx| state.set_scroll_offset(point(gpui::px(-50.0), state.scroll_offset().y), cx));
    });
    frame(cx);
    host.update_in(cx, |host, window, cx| host.text.as_ref().unwrap().set(&wide, 10, window, cx));
    frame(cx);
    let x = host.read_with(cx, |host, cx| host.text.as_ref().unwrap().state.read(cx).scroll_offset().x);
    assert_eq!(x, gpui::px(-50.0));
}

#[gpui::test]
fn a_jump_bands_the_line_for_a_moment_and_then_asks_for_no_frame(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 0, cx);
    host.update_in(cx, |host, window, cx| host.text.as_mut().unwrap().go_to(500, (505, 505), window, cx));
    for _ in 0..4 {
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        frame(cx);
    }
    assert_eq!(top(&host, cx), 500);
    let strength = |cx: &mut VisualTestContext| host.read_with(cx, |host, _| host.text.as_ref().unwrap().strength.get());
    assert_eq!(strength(cx), 1.0);
    cx.executor().advance_clock(crate::code_jump::MARK_STAYS);
    for _ in 0..5 {
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        frame(cx);
    }
    assert_eq!(strength(cx), 0.0);
    assert_eq!(cx.update(|window, cx| window.simulate_next_frame(cx)), 0, "frames are asked for after the end");
}

/// Puts in the places of `rows` blank rows above buffer line `row`, as the slot does in the frame it draws.
fn places(host: &mut Host, row: usize, rows: u32, cx: &mut Context<Host>) {
    let place = crate::Place { id: 1, row, rows, open: rows > 0 };
    host.text.as_mut().unwrap().set_marks(Rc::from([]), vec![place], cx);
}

fn first(host: &Entity<Host>, cx: &mut VisualTestContext) -> u32 {
    host.read_with(cx, |host, cx| host.text.as_ref().unwrap().first_line(cx).unwrap())
}

#[gpui::test]
fn a_block_that_moves_across_the_view_at_a_new_read_leaves_the_line_read(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 100, cx);
    // Listed shut, then opened.
    host.update(cx, |host, cx| places(host, 10, 0, cx));
    frame(cx);
    host.update(cx, |host, cx| places(host, 10, 5, cx));
    frame(cx);
    assert_eq!((first(&host, cx), top(&host, cx)), (100, 105));
    // The same block stands far below now.
    host.update_in(cx, |host, window, cx| {
        host.text.as_ref().unwrap().set(&file(), 100, window, cx);
        places(host, 200, 5, cx);
    });
    frame(cx);
    assert_eq!((first(&host, cx), top(&host, cx)), (100, 100));
}

#[gpui::test]
fn a_text_opened_with_old_lines_shown_above_starts_on_the_line_asked(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 0, cx);
    host.update_in(cx, |host, window, cx| {
        host.text = Some(CodeText::new("rust", &file(), 100, window, cx));
        places(host, 10, 5, cx);
    });
    frame(cx);
    frame(cx);
    assert_eq!((first(&host, cx), top(&host, cx)), (100, 105));
}

#[gpui::test]
fn a_block_that_grows_above_during_a_glide_does_not_stop_it_short(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 100, cx);
    host.update(cx, |host, cx| places(host, 10, 0, cx));
    frame(cx);
    host.update(cx, |host, cx| places(host, 10, 1, cx));
    frame(cx);
    let jump = host.update_in(cx, |host, window, cx| host.text.as_mut().unwrap().go_to(500, (505, 505), window, cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(40));
    frame(cx);
    host.update(cx, |host, cx| places(host, 10, 6, cx));
    for _ in 0..4 {
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        frame(cx);
    }
    assert_eq!((first(&host, cx), top(&host, cx)), (500, 506));
    assert!(host.read_with(cx, |host, cx| host.text.as_ref().unwrap().stayed(jump, cx)));
}

#[cfg(test)]
#[path = "code_fold_tests.rs"]
mod folds;
