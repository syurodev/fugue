use std::time::{Duration, Instant};

use gpui::{div, px, Context, TestAppContext, VisualTestContext, Window};
use gpui_component::Root;

use super::*;
use crate::grow::grow;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn only_what_a_press_opened_a_moment_ago_fades_and_it_ends_opaque() {
    let (start, rise) = (Instant::now(), ms(180));
    assert_eq!(unfold_alpha(None, start, rise), 1.0, "open before anyone pressed it");
    assert_eq!(unfold_alpha(Some((start, None)), start, rise), 0.0);
    assert!((unfold_alpha(Some((start, None)), start + ms(90), rise) - 0.5).abs() < 1e-6);
    assert_eq!(unfold_alpha(Some((start, None)), start + rise, rise), 1.0, "a row scrolled back to asks for no frames");
}

#[test]
fn what_is_closed_is_built_only_for_a_moment_after_a_press() {
    let now = Instant::now();
    assert!(in_sight(true, None));
    assert!(!in_sight(false, None));
    assert!(in_sight(false, Some((now, None))));
    assert!(!in_sight(false, now.checked_sub(Duration::from_secs(5)).map(|at| (at, None))));
}

/// A row with a block in it, a line of the row under the block, and a marker under the row.
struct Host {
    open: bool,
    press: Option<Press>,
    height: f32,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let block = in_sight(self.open, self.press).then(|| unfold("block", self.open, div().w_full().h(px(self.height)), self.press));
        let line = div().debug_selector(|| "line".into()).h(px(10.0));
        div()
            .w(px(300.0))
            .flex()
            .flex_col()
            .child(grow("row", div().flex().flex_col().children(block).child(line)))
            .child(div().debug_selector(|| "below".into()).h(px(10.0)))
    }
}

fn open(reduced: bool, cx: &mut TestAppContext) -> (gpui::Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
        cx.set_reduce_motion(reduced);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let host = cx.new(|_| Host { open: true, press: None, height: 100.0 });
        shown = Some(host.clone());
        Root::new(host, window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (shown.unwrap(), cx)
}

fn frame(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(ms(millis));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

fn below(cx: &mut VisualTestContext) -> f32 {
    f32::from(cx.debug_bounds("below").unwrap().top())
}

/// The height the block is drawn at, or `None` when it is not drawn.
fn block(cx: &mut VisualTestContext) -> Option<f32> {
    cx.debug_bounds("block").map(|bounds| f32::from(bounds.size.height))
}

fn close(host: &gpui::Entity<Host>, cx: &mut VisualTestContext) {
    for _ in 0..20 {
        frame(20, cx);
    }
    host.update(cx, |host, cx| {
        host.open = false;
        host.press = Some((Instant::now(), None));
        cx.notify();
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_block_that_a_press_closes_is_rolled_up_and_what_is_below_follows_it(cx: &mut TestAppContext) {
    let (host, cx) = open(false, cx);
    close(&host, cx);
    frame(0, cx);
    assert_eq!(below(cx), 110.0, "it went at once");
    assert_eq!(block(cx), Some(100.0), "what was in it is gone before it is closed");
    frame(60, cx);
    let part = below(cx);
    assert!(part > 10.0 && part < 110.0, "{part} is not on the way");
    assert_eq!(block(cx), Some(part - 10.0), "the room and what is rolled up in it do not move together");
    // The row's own slide does not trail behind what closes inside it.
    for _ in 0..11 {
        frame(20, cx);
    }
    assert_eq!(below(cx), 10.0);
    assert_eq!(block(cx), None, "it is still built after it left");
}

#[gpui::test]
fn reduced_motion_closes_at_once(cx: &mut TestAppContext) {
    let (host, cx) = open(true, cx);
    close(&host, cx);
    assert_eq!(below(cx), 10.0);
}

/// The line of the same row that stands under the block.
fn line(cx: &mut VisualTestContext) -> f32 {
    f32::from(cx.debug_bounds("line").unwrap().top())
}

fn change(host: &gpui::Entity<Host>, open: bool, press: bool, height: f32, cx: &mut VisualTestContext) {
    host.update(cx, |host, cx| {
        (host.open, host.height) = (open, height);
        if press {
            host.press = Some((Instant::now(), None));
        }
        cx.notify();
    });
    cx.run_until_parked();
}

/// A list row that a scroll brings back shortly after a press: nothing replays.
/// Closed just after it was drawn, as a thought that ends early is: it leaves once and does not come back.
#[gpui::test]
fn a_block_closed_just_after_it_was_drawn_leaves_once(cx: &mut TestAppContext) {
    let (host, cx) = open(false, cx);
    change(&host, false, true, 100.0, cx);
    let mut heights = vec![block(cx).unwrap_or(0.0)];
    for _ in 0..40 {
        // Drawn again and again, as a row is while the reply under it is written.
        host.update(cx, |_, cx| cx.notify());
        frame(20, cx);
        heights.push(block(cx).unwrap_or(0.0));
    }
    assert!(heights.windows(2).all(|two| two[1] <= two[0]), "it came back: {heights:?}");
    assert_eq!(heights.last(), Some(&0.0), "{heights:?}");
}

#[gpui::test]
fn a_block_first_drawn_closed_is_gone_at_once(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let host = cx.new(|_| Host { open: false, press: Some((Instant::now(), None)), height: 100.0 });
        Root::new(host, window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!((block(cx), line(cx)), (None, 0.0));
}

#[gpui::test]
fn a_block_that_a_press_opens_pushes_the_rest_of_its_row_a_step_at_a_time(cx: &mut TestAppContext) {
    let (host, cx) = open(false, cx);
    change(&host, false, false, 100.0, cx);
    for _ in 0..20 {
        frame(20, cx);
    }
    change(&host, true, true, 100.0, cx);
    assert_eq!(line(cx), 0.0, "it took its whole room at once");
    frame(0, cx);
    frame(60, cx);
    let part = line(cx);
    assert!(part > 0.0 && part < 100.0, "{part} is not on the way");
    assert_eq!(below(cx), part + 10.0, "the row trails behind what opens inside it");
    for _ in 0..20 {
        frame(20, cx);
    }
    assert_eq!((line(cx), below(cx)), (100.0, 110.0));
}

#[gpui::test]
fn what_grows_late_inside_an_open_block_pushes_the_rest_of_its_row_a_step_at_a_time(cx: &mut TestAppContext) {
    let (host, cx) = open(false, cx);
    for _ in 0..20 {
        frame(20, cx);
    }
    change(&host, true, false, 200.0, cx);
    frame(0, cx);
    frame(60, cx);
    let part = line(cx);
    assert!(part > 100.0 && part < 200.0, "{part} is not on the way");
    assert_eq!(below(cx), part + 10.0, "the row trails behind what grows inside it");
    for _ in 0..20 {
        frame(20, cx);
    }
    assert_eq!((line(cx), below(cx)), (200.0, 210.0));
}

#[test]
fn what_was_shown_whole_stays_whole_until_it_is_opened_again() {
    let (start, rise) = (Instant::now(), ms(180));
    let press = Some((start, None));
    let mut whole = None;
    assert_eq!(shown_alpha(&mut whole, press, true, start, rise), 1.0);
    assert_eq!(shown_alpha(&mut whole, press, false, start + ms(90), rise), 1.0, "it faded out again");
    let again = start + ms(1000);
    assert_eq!(shown_alpha(&mut whole, Some((again, None)), false, again, rise), 0.0);
}

#[gpui::test]
fn what_was_closed_at_once_does_not_come_back_to_be_rolled_up(cx: &mut TestAppContext) {
    let (host, cx) = open(false, cx);
    cx.deactivate_window();
    close(&host, cx);
    assert_eq!(block(cx), None);
    cx.update(|window, _| window.activate_window());
    host.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    frame(20, cx);
    assert_eq!(block(cx), None, "the closed block came back");
    host.update(cx, |host, cx| {
        host.open = true;
        host.press = Some((Instant::now(), None));
        cx.notify();
    });
    cx.run_until_parked();
    frame(20, cx);
    frame(20, cx);
    let height = block(cx).unwrap_or_default();
    assert!(height < 100.0, "opened again it does not grow: {height}");
}
