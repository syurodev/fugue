use gpui::{Context, Render, TestAppContext, VisualTestContext};

use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn words_drawn_for_the_first_time_are_whole() {
    let mut words = Words::new("Read a".into());
    assert_eq!(words.step(&"Read a".into(), Instant::now(), ms(200)), 1.0);
}

#[test]
fn new_words_rise_from_nothing_over_the_span_and_then_rest() {
    let start = Instant::now();
    let mut words = Words::new("Read a".into());
    let next = SharedString::from("Read b");
    assert_eq!(words.step(&next, start, ms(200)), 0.0);
    assert!((words.step(&next, start + ms(100), ms(200)) - 0.5).abs() < 1e-6);
    assert_eq!(words.step(&next, start + ms(200), ms(200)), 1.0);
    assert_eq!(words.step(&next, start + ms(900), ms(200)), 1.0);
}

#[test]
fn words_that_change_again_start_over() {
    let start = Instant::now();
    let mut words = Words::new("Read a".into());
    words.step(&"Read b".into(), start, ms(200));
    assert_eq!(words.step(&"Read c".into(), start + ms(100), ms(200)), 0.0);
}

struct Host {
    words: SharedString,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        arriving("words", self.words.clone(), div().child(self.words.clone()))
    }
}

/// How many callbacks wait for the next frame once the view has settled.
fn frames(cx: &mut VisualTestContext) -> usize {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.simulate_next_frame(cx);
    });
    cx.run_until_parked();
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    asked
}

/// The frames asked for right after the words change, and again long after.
fn frames_around_a_change(reduced: bool, behind: bool, cx: &mut TestAppContext) -> (usize, usize, usize) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(reduced);
    });
    let (host, cx) = cx.add_window_view(|_, _| Host { words: "Read a".into() });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    if behind {
        cx.deactivate_window();
    }
    let still = frames(cx);
    host.update(cx, |host, cx| {
        host.words = "Read b".into();
        cx.notify();
    });
    let changed = frames(cx);
    cx.executor().advance_clock(ms(1000));
    frames(cx);
    (still, changed, frames(cx))
}

#[gpui::test]
fn a_change_of_words_asks_for_frames_until_they_have_arrived(cx: &mut TestAppContext) {
    let (still, changed, after) = frames_around_a_change(false, false, cx);
    assert_eq!(still, 0, "frames for words that only stand");
    assert!(changed > 0, "the new words do not come in");
    assert_eq!(after, 0, "frames after they arrived");
}

#[gpui::test]
fn reduced_motion_shows_new_words_at_once(cx: &mut TestAppContext) {
    assert_eq!(frames_around_a_change(true, false, cx), (0, 0, 0));
}

#[gpui::test]
fn a_window_behind_shows_new_words_at_once(cx: &mut TestAppContext) {
    assert_eq!(frames_around_a_change(false, true, cx), (0, 0, 0));
}

#[gpui::test]
fn words_that_changed_while_the_window_was_behind_do_not_fade_when_it_comes_back(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (host, cx) = cx.add_window_view(|_, _| Host { words: "Read a".into() });
    cx.update(|window, _| window.activate_window());
    frames(cx);
    cx.deactivate_window();
    host.update(cx, |host, cx| {
        host.words = "Read b".into();
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, _| window.activate_window());
    assert_eq!(frames(cx), 0, "words already shown faded in again");
}
