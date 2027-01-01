//! How approval cards and the stopped banner come and go in the demo's frame (FUG-635): a card is at its full height
//! at once, one that leaves folds away and answers nothing, and the reader of the transcript keeps their place.

use std::time::{Duration, Instant};

use fugue_module_session::TranscriptView;
use fugue_store::{ApprovalPhase, SessionStore, Transcript, MOVE_GUARD};
use gpui::prelude::*;
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::frame::{AppFrame, FrameInit};
use crate::{grid_keys, sample_data};

const SESSION: &str = sample_data::ACTIVE_SESSION_ID;

fn prepare(cx: &mut TestAppContext, reduced: bool) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
        cx.set_reduce_motion(reduced);
    });
}

/// What the card tests hold: the store whose approvals the view draws, and the view's transcript.
struct Shown {
    store: Entity<SessionStore>,
    transcript: Entity<Transcript>,
}

/// A transcript view of the demo's host rows, with `numbers` pending when it opens.
fn open<'a>(cx: &'a mut TestAppContext, numbers: &[usize], reduced: bool) -> (Shown, &'a mut VisualTestContext) {
    prepare(cx, reduced);
    let mut shown = None;
    let numbers = numbers.to_vec();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        store.update(cx, |store, cx| store.demo_pending(1, SESSION, &numbers, cx));
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let approvals = store.read(cx).approvals().clone();
        let view = cx.new(|cx| TranscriptView::new(transcript.clone(), approvals, cx));
        shown = Some(Shown { store, transcript });
        Root::new(view, window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    draw(cx);
    draw(cx);
    // The cards of this first list are guarded like any new one; a test's clicks come after that.
    pass(guard_ms(), cx);
    (shown.unwrap(), cx)
}

/// The demo's frame showing one session, for the banner that stands between its transcript and composer.
fn open_frame(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    prepare(cx, false);
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(sample_data::workspaces(), SESSION, cx));
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id: "main", demo: true };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let frame = frame.unwrap();
    cx.run_until_parked();
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        assert!(frame.grid.set_session(slot, SESSION));
        frame.grid_changed(cx);
    });
    draw(cx);
    (frame, cx)
}

fn guard_ms() -> u64 {
    MOVE_GUARD.as_millis() as u64
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn pass(ms: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    draw(cx);
}

fn pend(shown: &Shown, seq: u64, numbers: &[usize], cx: &mut VisualTestContext) {
    shown.store.update(cx, |store, cx| store.demo_pending(seq, SESSION, numbers, cx));
    draw(cx);
}

fn phase(shown: &Shown, n: usize, cx: &mut VisualTestContext) -> Option<ApprovalPhase> {
    let approvals = shown.store.read_with(cx, |store, _| store.approvals().clone());
    approvals.read_with(cx, |approvals, _| approvals.state().entry(&format!("demo-request-{n}")).map(|e| e.phase.clone()))
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector)
}

fn height(selector: &'static str, cx: &mut VisualTestContext) -> Pixels {
    bounds(selector, cx).map_or(screen_px(0.0), |b| b.size.height)
}

fn press(at: gpui::Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_click(at, gpui::Modifiers::none());
    draw(cx);
}

const FIRST: &str = "approval-row-demo-request-1";
const SECOND: &str = "approval-row-demo-request-2";

#[gpui::test]
fn a_card_takes_its_full_room_at_once_whether_it_was_pending_or_arrives(cx: &mut TestAppContext) {
    let (shown, cx) = open(cx, &[1], false);
    let at_open = height(FIRST, cx);
    assert!(at_open > screen_px(0.0), "a pending card is not drawn");
    pend(&shown, 2, &[1, 2], cx);
    let arriving = height(SECOND, cx);
    pass(400, cx);
    assert_eq!(arriving, height(SECOND, cx), "the arriving card grew");
    assert_eq!(at_open, height(FIRST, cx));
}

#[gpui::test]
fn the_cards_take_the_cap_of_a_resized_pane_with_no_other_draw(cx: &mut TestAppContext) {
    let (_, cx) = open(cx, &[1, 2, 3], false);
    let resize = |height: f32, cx: &mut VisualTestContext| cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(height)));
    resize(1080.0, cx);
    draw(cx);
    pass(400, cx);
    resize(420.0, cx);
    // Not `draw`: its refresh would show the new cap whether or not the view asks for the frame.
    cx.run_until_parked();
    let at_rest = bounds(FIRST, cx);
    draw(cx);
    assert_eq!(at_rest, bounds(FIRST, cx), "the cards stayed where the old pane's cap had put them");
}

#[gpui::test]
fn an_answered_card_folds_away_in_its_time(cx: &mut TestAppContext) {
    let (shown, cx) = open(cx, &[1], false);
    let full = height(FIRST, cx);
    pend(&shown, 2, &[], cx);
    assert_eq!(height(FIRST, cx), full, "the leaving card jumped");
    pass(100, cx);
    let folding = height(FIRST, cx);
    assert!(folding > screen_px(0.0) && folding < full, "{folding:?} of {full:?}");
    pass(200, cx);
    assert_eq!(bounds(FIRST, cx), None);
}

#[gpui::test]
fn under_reduced_motion_a_leaving_card_fades_without_folding(cx: &mut TestAppContext) {
    let (shown, cx) = open(cx, &[1], true);
    let full = height(FIRST, cx);
    pend(&shown, 2, &[], cx);
    pass(60, cx);
    assert_eq!(height(FIRST, cx), full);
    pass(200, cx);
    assert_eq!(bounds(FIRST, cx), None);
}

#[gpui::test]
fn a_double_click_sends_one_answer_and_a_leaving_card_takes_none(cx: &mut TestAppContext) {
    // Three cards, so the line that counts them stays and the card above lands exactly where the answered one stood.
    let (shown, cx) = open(cx, &[1, 2, 3], false);
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(1400.0)));
    draw(cx);
    let allow = bounds("approval-demo-request-3-allowed", cx).unwrap().center();
    press(allow, cx);
    assert_eq!(phase(&shown, 3, cx), Some(ApprovalPhase::Inflight));
    press(allow, cx);
    assert_eq!(phase(&shown, 2, cx), Some(ApprovalPhase::Idle));
    // The host accepts: the lower card leaves, and those above slide down over the place that was pressed. The fold takes
    // 180 ms of the guard's 300.
    pend(&shown, 2, &[1, 2], cx);
    press(allow, cx);
    assert_eq!(phase(&shown, 2, cx), Some(ApprovalPhase::Idle), "a click on the leaving card answered another");
    pass(200, cx);
    assert_eq!(bounds("approval-row-demo-request-3", cx), None);
    assert!(bounds("approval-demo-request-2-allowed", cx).unwrap().contains(&allow), "no button slid under the pointer");
    press(allow, cx);
    assert_eq!(phase(&shown, 2, cx), Some(ApprovalPhase::Idle), "a click meant for the folded card answered another");
    // Once the guard is over the same place answers the card that stands there now.
    pass(guard_ms() - 200, cx);
    press(allow, cx);
    assert_eq!(phase(&shown, 2, cx), Some(ApprovalPhase::Inflight), "the card left behind takes clicks again");
}

#[gpui::test]
fn a_locked_vault_drops_a_leaving_card_at_once(cx: &mut TestAppContext) {
    let (shown, cx) = open(cx, &[1], false);
    pend(&shown, 2, &[], cx);
    pass(50, cx);
    assert!(bounds(FIRST, cx).is_some());
    let approvals = shown.store.read_with(cx, |store, _| store.approvals().clone());
    approvals.update(cx, |approvals, cx| approvals.vault_locked(cx));
    draw(cx);
    assert_eq!(bounds(FIRST, cx), None);
}

#[gpui::test]
fn a_reader_scrolled_up_keeps_their_place_and_the_tail_stays_at_the_end(cx: &mut TestAppContext) {
    let (shown, cx) = open(cx, &[], false);
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(420.0)));
    draw(cx);
    let scroller = shown.transcript.read_with(cx, |t, _| t.scroller().clone());
    assert!(scroller.read_with(cx, |s, _| s.is_following_tail()));
    pend(&shown, 2, &[1], cx);
    pass(400, cx);
    pend(&shown, 3, &[], cx);
    pass(400, cx);
    assert!(scroller.read_with(cx, |s, _| s.is_following_tail() && !s.is_scrolled_up()), "the view left the end");
    scroller.update(cx, |s, cx| {
        assert!(s.scroll_to_item(1, cx), "the transcript is too short to scroll up in");
    });
    draw(cx);
    assert!(scroller.read_with(cx, |s, _| s.is_scrolled_up()), "the reader is still at the end");
    let top = |cx: &mut VisualTestContext| scroller.read_with(cx, |s, _| s.logical_scroll_top());
    let place = top(cx);
    for (seq, numbers) in [(4, &[1][..]), (5, &[][..])] {
        pend(&shown, seq, numbers, cx);
        for _ in 0..4 {
            pass(60, cx);
            let now = top(cx);
            assert_eq!((now.item_ix, now.offset_in_item), (place.item_ix, place.offset_in_item), "the reader's place moved");
        }
    }
}

#[gpui::test]
fn the_stopped_banner_folds_in_and_out(cx: &mut TestAppContext) {
    let (frame, cx) = open_frame(cx);
    let pane = frame.read_with(cx, |frame, cx| frame.store.read(cx).pane(SESSION).unwrap().clone());
    let composer = pane.composer;
    let scroller = pane.transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| assert!(s.scroll_to_item(1, cx)));
    draw(cx);
    assert!(scroller.read_with(cx, |s, _| s.is_scrolled_up()));
    let top =
        |cx: &mut VisualTestContext| scroller.read_with(cx, |s, _| (s.logical_scroll_top().item_ix, s.logical_scroll_top().offset_in_item));
    let place = top(cx);
    composer.update(cx, |composer, cx| composer.demo_set_stopped(true, cx));
    draw(cx);
    let entering = height("stopped-notice", cx);
    pass(400, cx);
    let full = height("stopped-notice", cx);
    assert!(entering < full, "{entering:?} of {full:?}");
    composer.update(cx, |composer, cx| composer.demo_set_stopped(false, cx));
    draw(cx);
    pass(100, cx);
    let folding = height("stopped-notice", cx);
    assert!(folding > screen_px(0.0) && folding < full, "{folding:?} of {full:?}");
    pass(200, cx);
    assert_eq!(bounds("stopped-notice", cx), None);
    assert_eq!(top(cx), place, "the banner moved the reader's place");
}
