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
    // A new text under the same old lines, which no call for marks moves again.
    host.update_in(cx, |host, window, cx| host.text.as_ref().unwrap().set(&file(), 200, window, cx));
    frame(cx);
    assert_eq!((first(&host, cx), top(&host, cx)), (200, 205));
}

#[gpui::test]
fn old_lines_above_are_counted_also_when_the_rows_prove_taller_than_guessed(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 0, cx);
    host.update_in(cx, |host, window, cx| {
        host.text = Some(CodeText::new("rust", &file(), 100, window, cx));
        places(host, 10, 5, cx);
        // The editor draws with taller rows than were guessed at.
        gpui_component::Theme::global_mut(cx).mono_font_size = gpui::px(20.0);
    });
    for _ in 0..3 {
        frame(cx);
    }
    assert_eq!((first(&host, cx), top(&host, cx)), (100, 105));
}

#[gpui::test]
fn a_jump_lands_on_its_line_though_a_block_grows_between_the_view_and_it(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 470, cx);
    host.update(cx, |host, cx| places(host, 480, 1, cx));
    frame(cx);
    host.update_in(cx, |host, window, cx| host.text.as_mut().unwrap().go_to(500, (505, 505), window, cx));
    frame(cx);
    host.update(cx, |host, cx| places(host, 480, 41, cx));
    for _ in 0..4 {
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        frame(cx);
    }
    assert_eq!((first(&host, cx), top(&host, cx)), (500, 541));
}

#[gpui::test]
fn the_blank_rows_take_the_colour_of_another_theme(cx: &mut TestAppContext) {
    let (host, cx) = open(13.0, 0, cx);
    let given = |cx: &mut VisualTestContext| {
        host.update(cx, |host, cx| places(host, 10, 5, cx));
        frame(cx);
        let tint = cx.update(|_, cx| crate::theme::Tokens::of(cx).tone_danger.bg);
        (host.read_with(cx, |host, _| host.text.as_ref().unwrap().blank_colour()), tint)
    };
    let (was, dark) = given(cx);
    assert_eq!(was, Some(dark));
    cx.update(|_, cx| crate::apply(gpui_component::ThemeMode::Light, cx));
    let (is, light) = given(cx);
    assert_ne!(dark, light);
    assert_eq!(is, Some(light));
}

/// Where a glide to line 500 stands a moment after it began, with the block above `rows` tall from then on.
fn under_way(rows: u32, cx: &mut TestAppContext) -> f32 {
    let (host, cx) = open(13.0, 100, cx);
    host.update(cx, |host, cx| places(host, 10, 0, cx));
    frame(cx);
    host.update(cx, |host, cx| places(host, 10, 1, cx));
    frame(cx);
    host.update_in(cx, |host, window, cx| host.text.as_mut().unwrap().go_to(500, (505, 505), window, cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(40));
    frame(cx);
    host.update(cx, |host, cx| places(host, 10, rows, cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(40));
    frame(cx);
    frame(cx);
    host.read_with(cx, |host, cx| {
        let state = host.text.as_ref().unwrap().state.read(cx);
        -f32::from(state.scroll_offset().y) / f32::from(state.line_height().unwrap())
    })
}

#[gpui::test]
fn a_glide_on_its_way_moves_with_a_block_that_grows_above(cx: &mut TestAppContext, other: &mut TestAppContext) {
    let (still, grown) = (under_way(1, cx), under_way(6, other));
    assert!(still > 101.0 && still < 500.0, "not on its way: {still}");
    assert!((grown - still - 5.0).abs() < 0.2, "{still} then {grown}");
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

/// A file left plain has a line under it that says why, and one in colours has none.
#[gpui::test]
fn a_file_without_colours_says_why_under_its_text(cx: &mut TestAppContext) {
    let (host, cx) = open(14.0, 0, cx);
    let why = |host: &Entity<Host>, cx: &mut VisualTestContext| host.read_with(cx, |host, _| host.text.as_ref().unwrap().colours.why());
    assert_eq!(why(&host, cx), None);
    assert!(cx.debug_bounds("code-plain").is_none());
    let large = "let a = 1;\n".repeat(crate::code_bounds::MAX_FILE_BYTES / 11 + 1);
    host.update_in(cx, |host, window, cx| host.text.as_ref().unwrap().set(&large, 0, window, cx));
    frame(cx);
    frame(cx);
    assert_eq!(why(&host, cx), Some(Plain::TooLarge));
    assert!(cx.debug_bounds("code-plain").is_some());
    host.update_in(cx, |host, window, cx| host.text.as_ref().unwrap().set("let b = 2;\n", 0, window, cx));
    frame(cx);
    frame(cx);
    assert_eq!(why(&host, cx), None);
    assert!(cx.debug_bounds("code-plain").is_none());
}

/// The line comes in under the text: the view stays on its line.
#[gpui::test]
fn the_colours_and_the_line_that_says_why_move_no_line(cx: &mut TestAppContext) {
    crate::code_remote::held::start();
    let (host, cx) = open(14.0, 1500, cx);
    let before = top(&host, cx);
    let jobs = crate::code_remote::held::take();
    assert_eq!(jobs.len(), 1);
    for job in jobs {
        let Some((_, answer, _)) = job() else { panic!("dropped") };
        answer(Err(crate::code_remote::ColourStop::TooSlow));
    }
    cx.executor().advance_clock(std::time::Duration::from_millis(100));
    frame(cx);
    frame(cx);
    assert!(cx.debug_bounds("code-plain").is_some());
    assert_eq!(top(&host, cx), before);
}
