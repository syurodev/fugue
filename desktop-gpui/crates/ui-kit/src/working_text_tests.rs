//! The sweep's rhythm, on the test clock.

use gpui::{Entity, TestAppContext};

use super::*;

#[derive(Default)]
struct View {
    clock: SweepClock<&'static str>,
}

fn follow(view: &Entity<View>, place: Option<&'static str>, cx: &mut TestAppContext) -> Option<u64> {
    view.update(cx, |view, cx| view.clock.follow(place, false, |view: &mut View| &mut view.clock, cx))
}

fn wait(millis: u64, cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
}

#[gpui::test]
fn a_place_sweeps_at_once_rests_and_sweeps_again_four_seconds_after_it_started(cx: &mut TestAppContext) {
    let view = cx.new(|_| View::default());
    assert_eq!(follow(&view, Some("a"), cx), Some(1));
    wait(1100, cx);
    assert_eq!(follow(&view, Some("a"), cx), Some(1), "the sweep ended early");
    wait(200, cx);
    assert_eq!(follow(&view, Some("a"), cx), None, "no rest after 1.2 s");
    wait(2600, cx);
    assert_eq!(follow(&view, Some("a"), cx), None, "the next sweep started early");
    wait(200, cx);
    assert_eq!(follow(&view, Some("a"), cx), Some(2));
}

#[gpui::test]
fn another_place_sweeps_at_once_and_none_holds_no_timer(cx: &mut TestAppContext) {
    let view = cx.new(|_| View::default());
    follow(&view, Some("a"), cx);
    wait(2000, cx);
    assert_eq!(follow(&view, Some("b"), cx), Some(2));
    assert_eq!(follow(&view, None, cx), None);
    assert!(!view.read_with(cx, |view, _| view.clock.is_running()), "a timer with nothing to sweep");
    wait(8000, cx);
    assert!(!view.read_with(cx, |view, _| view.clock.is_running()));
}

#[gpui::test]
fn a_view_that_is_no_longer_drawn_gives_its_timer_up(cx: &mut TestAppContext) {
    let view = cx.new(|_| View::default());
    follow(&view, Some("a"), cx);
    wait(4100, cx);
    wait(4000, cx);
    assert!(!view.read_with(cx, |view, _| view.clock.is_running()));
    assert_eq!(follow(&view, Some("a"), cx), Some(3), "drawn again, it sweeps at once");
}

#[gpui::test]
fn a_sweep_behind_takes_twice_as_long_and_comes_as_often(cx: &mut TestAppContext) {
    let view = cx.new(|_| View::default());
    let behind =
        |cx: &mut TestAppContext| view.update(cx, |view, cx| view.clock.follow(Some("a"), true, |view: &mut View| &mut view.clock, cx));
    assert_eq!(behind(cx), Some(1));
    wait(2300, cx);
    assert_eq!(behind(cx), Some(1), "the slow sweep was cut short");
    wait(200, cx);
    assert_eq!(behind(cx), None, "no rest after 2.4 s");
    wait(1600, cx);
    assert_eq!(behind(cx), Some(2));
}
