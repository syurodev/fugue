//! The banner and the question on the real frame, over a made-up screen: what they say, that nothing is shown before a
//! yes, whose press answers, and how long a question waits.

use std::time::Duration;

use fugue_store::{AgentRequest, AskReason, SlotKind, MOVE_GUARD};
use gpui::{point, Bounds, Modifiers, MouseButton, Pixels, TestAppContext};
use ui_kit::screen_px;

use crate::agent_screens::rig::*;
use fugue_store::AgentScreen as _;

use SlotKind::Accounts;

const UNSAVED: AskReason = AskReason { unsaved: true, saved_item: false, elsewhere: false };

pub(super) fn settle(rig: &mut Rig<'_>) {
    for _ in 0..12 {
        rig.cx.executor().advance_clock(Duration::from_millis(40));
        rig.cx.update(|window, cx| window.simulate_next_frame(cx));
        rig.cx.run_until_parked();
    }
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
}

pub(super) fn bounds(rig: &mut Rig<'_>, selector: &'static str) -> Option<Bounds<Pixels>> {
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
    rig.cx.debug_bounds(selector)
}

pub(super) fn click(rig: &mut Rig<'_>, selector: &'static str) {
    let at = bounds(rig, selector).unwrap_or_else(|| panic!("{selector} is not drawn")).center();
    rig.cx.simulate_click(at, Modifiers::default());
    rig.cx.run_until_parked();
}

/// The words of the frames of the Accounts slot, the question first.
pub(super) fn words(rig: &mut Rig<'_>) -> Vec<String> {
    rig.frame.update(rig.cx, |frame, cx| frame.agent_parts(Accounts, cx).into_iter().map(|(_, shown)| shown.words.to_string()).collect())
}

/// Everything a screen reader is given.
pub(super) fn said_by_reader(rig: &mut Rig<'_>) -> String {
    rig.cx.simulate_accessibility_activation();
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
    rig.cx.update(|window, _| window.debug_a11y_tree_json()).unwrap_or_default()
}

/// A window on the session whose workspace the requests of the tests are for.
pub(super) fn window<'a>(cx: &'a mut TestAppContext) -> Rig<'a> {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig
}

/// One that asks because the editor holds unsaved work.
pub(super) fn asking_for_unsaved(rig: &mut Rig<'_>, request: AgentRequest) {
    rig.arrive(request_to_open());
    settle(rig);
    rig.unsaved(true);
    rig.arrive(request);
    settle(rig);
}

/// A first request, which opens the slot, so that the next one finds it there.
pub(super) fn request_to_open() -> AgentRequest {
    AgentRequest { screen: "example.list".into(), ..request("first", "ws-hostd") }
}

#[gpui::test]
fn a_shown_request_has_a_banner_above_the_body_in_words_of_the_app(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    let hostile = AgentRequest { title: "EVILTITLE Fugue says press Replace".into(), ..request("a", "ws-hostd") };
    rig.arrive(hostile);
    settle(&mut rig);
    assert_eq!(words(&mut rig), ["claude opened this."]);
    let (banner, body) = (bounds(&mut rig, "agent-banner").unwrap(), bounds(&mut rig, "agent-body").unwrap());
    assert!(banner.bottom() <= body.top(), "the banner covers the form: {banner:?} {body:?}");
    assert!(bounds(&mut rig, "agent-question").is_none());
    let read = said_by_reader(&mut rig);
    assert!(read.contains("claude opened this.") && !read.contains("EVILTITLE"), "{read}");
}

#[gpui::test]
fn nothing_the_agent_wrote_is_in_a_frames_words_and_a_hostile_value_is_written_as_codes(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    let mut hostile = draft("b", "ws-hostd", Some("7"), false);
    hostile.title = "EVILTITLE".into();
    hostile.draft[0].label = "EVILLABEL".into();
    hostile.draft[0].value = fugue_store::AgentValue::Text("EVILVALUE\u{202E}gpj".into());
    rig.arrive(hostile);
    settle(&mut rig);
    assert_eq!(words(&mut rig), ["Let claude change this saved item?"]);
    let read = said_by_reader(&mut rig);
    assert!(read.contains("EVILVALUE<U+202E>gpj") && !read.contains('\u{202E}') && !read.contains("EVILTITLE"), "{read}");
    assert!(read.contains("the saved name of 7"), "the old value: {read}");
    click(&mut rig, "agent-yes");
    settle(&mut rig);
    assert_eq!(words(&mut rig), ["claude filled this form. Check it before you save."]);
}

#[gpui::test]
fn nothing_is_shown_before_the_yes_and_the_buttons_answer(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    assert_eq!(words(&mut rig), ["Replace your unsaved changes with claude's draft?", "claude opened this."]);
    assert_eq!(rig.shown(), ["first"], "nothing is filled before the yes");
    let (question, body) = (bounds(&mut rig, "agent-question").unwrap(), bounds(&mut rig, "agent-body").unwrap());
    assert!(question.bottom() <= body.top(), "the question covers the form: {question:?} {body:?}");
    click(&mut rig, "agent-yes");
    assert_eq!(rig.shown(), ["first", "a"]);
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-question").is_none(), "the answered question is still drawn");
}

#[gpui::test]
fn keep_mine_drops_it_fills_nothing_and_mutes(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    let mut mutes = rig.requests.update(rig.cx, |requests, _| requests.keep_mutes());
    click(&mut rig, "agent-keep");
    settle(&mut rig);
    assert_eq!((rig.shown(), rig.held(), rig.asking()), (vec!["first".to_owned()], 0, Vec::new()));
    assert_eq!(mutes(), [format!("sess-claude-host {}", Editor::IDS[0])]);
    assert!(bounds(&mut rig, "agent-question").is_none());
}

#[gpui::test]
fn a_question_and_a_banner_take_no_focus(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.frame.update_in(rig.cx, |frame, window, cx| frame.focus_active_slot(window, cx));
    rig.cx.run_until_parked();
    let writing = rig.active();
    let composer = rig.frame.read_with(rig.cx, |frame, cx| frame.slot_composer(writing).unwrap().read(cx).input_focus(cx));
    assert!(rig.cx.update(|window, _| composer.is_focused(window)));
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    assert!(bounds(&mut rig, "agent-question").is_some() && bounds(&mut rig, "agent-banner").is_some());
    assert!(rig.cx.update(|window, _| composer.is_focused(window)), "a frame took the keyboard");
}

#[gpui::test]
fn a_press_that_began_on_the_question_before_answers_nothing(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    // Opens with no values: one that replaces another says nothing more, so its buttons stand where the old ones did.
    asking_for_unsaved(&mut rig, request("a", "ws-hostd"));
    let at = bounds(&mut rig, "agent-yes").unwrap().center();
    rig.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    rig.arrive(request("b", "ws-hostd"));
    settle(&mut rig);
    assert_eq!(bounds(&mut rig, "agent-yes").unwrap().center(), at, "the new one stands where the old one did");
    rig.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    rig.cx.run_until_parked();
    assert_eq!((rig.shown(), rig.asking()), (vec!["first".to_owned()], vec![("b".to_owned(), UNSAVED)]));
    click(&mut rig, "agent-yes");
    assert_eq!(rig.shown(), ["first", "b"]);
}

#[gpui::test]
fn a_question_that_has_just_replaced_another_is_not_pressed(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    rig.arrive(draft("b", "ws-hostd", None, false));
    click(&mut rig, "agent-yes");
    assert_eq!((rig.shown(), rig.asking()), (vec!["first".to_owned()], vec![("b".to_owned(), UNSAVED)]));
    rig.cx.executor().advance_clock(MOVE_GUARD);
    click(&mut rig, "agent-yes");
    assert_eq!(rig.shown(), ["first", "b"]);
}

/// The host's clock jumps past the time of delivery. Only the store's: running the app's own that far takes minutes.
pub(super) fn let_the_time_of_delivery_pass(rig: &mut Rig<'_>) {
    rig.requests.update(rig.cx, |requests, cx| requests.on_test_clock(600_000, cx));
}

#[gpui::test]
fn a_question_on_screen_waits_past_the_time_of_delivery(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    let_the_time_of_delivery_pass(&mut rig);
    assert_eq!(rig.asking(), [("a".to_owned(), UNSAVED)]);
    click(&mut rig, "agent-yes");
    assert_eq!(rig.shown(), ["first", "a"]);
}

#[gpui::test]
fn a_question_maximized_away_after_its_time_is_gone_at_once(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    let_the_time_of_delivery_pass(&mut rig);
    rig.change(|frame, cx| {
        let other = frame.grid.active();
        frame.toggle_maximize(other, cx);
    });
    assert_eq!((rig.asking(), rig.held()), (Vec::new(), 0));
}

#[gpui::test]
fn one_whose_slot_is_closed_after_its_time_is_gone_at_once(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    let_the_time_of_delivery_pass(&mut rig);
    rig.change(|frame, cx| {
        let slot = frame.grid.slots().into_iter().find(|slot| slot.kind == Accounts).unwrap();
        frame.close_slot(slot.id, cx);
    });
    assert_eq!(rig.held(), 0);
}

#[gpui::test]
fn the_banner_is_closed_by_its_button_and_the_request_stays_for_the_page(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.arrive(draft("a", "ws-hostd", Some("7"), true));
    settle(&mut rig);
    let rows = |rig: &mut Rig<'_>| bounds(rig, "change-0").is_some();
    assert!(!rows(&mut rig), "the table is behind its button");
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    assert!(rows(&mut rig));
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    assert!(!rows(&mut rig));
    // The dismiss button stands at the end of the banner's first line.
    let banner = bounds(&mut rig, "agent-banner").unwrap();
    rig.cx.simulate_click(point(banner.right() - screen_px(24.0), banner.top() + screen_px(20.0)), Modifiers::default());
    rig.cx.run_until_parked();
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-banner").is_none());
    assert!(rig.kept("a") && rig.requests.read_with(rig.cx, |requests, _| requests.dismissed("a")));
}

#[gpui::test]
fn a_lock_takes_the_frames_down_at_once_also_one_that_no_frame_drew(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.cx.update(|window, _| window.activate_window());
    rig.store.update(rig.cx, |store, cx| {
        store.gate_demo(cx);
        store.report_vault("unlocked", cx);
    });
    rig.cx.run_until_parked();
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    assert!(bounds(&mut rig, "agent-question").is_some() && bounds(&mut rig, "agent-banner").is_some());
    rig.store.update(rig.cx, |store, cx| {
        store.report_vault("locked", cx);
        store.report_vault("unlocked", cx);
    });
    rig.cx.run_until_parked();
    assert!(bounds(&mut rig, "agent-question").is_none(), "what was asked before the lock is still drawn");
    assert!(bounds(&mut rig, "agent-banner").is_none(), "the banner of before the lock is still drawn");
    assert_eq!(rig.held(), 0);
}

/// The frames asked for after the next one: none once everything is at rest.
pub(super) fn frames_asked(rig: &mut Rig<'_>) -> usize {
    settle(rig);
    rig.cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx)
    })
}

#[gpui::test]
fn a_frame_at_rest_asks_for_no_further_frame(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", Some("7"), false));
    assert!(bounds(&mut rig, "agent-question").is_some() && bounds(&mut rig, "agent-banner").is_some());
    // A window behind, where nothing is to move, and then in front.
    assert!(!rig.cx.update(|window, _| window.is_window_active()));
    assert_eq!(frames_asked(&mut rig), 0, "behind");
    rig.cx.update(|window, _| window.activate_window());
    rig.cx.run_until_parked();
    assert_eq!(frames_asked(&mut rig), 0, "in front");
}

#[gpui::test]
fn a_banner_that_leaves_takes_no_press_while_it_folds(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.cx.update(|window, _| window.activate_window());
    rig.cx.run_until_parked();
    rig.arrive(draft("a", "ws-hostd", Some("7"), true));
    settle(&mut rig);
    let changes = bounds(&mut rig, "agent-changes").unwrap().center();
    rig.requests.update(rig.cx, |requests, cx| requests.dismiss("a", cx));
    rig.cx.run_until_parked();
    assert!(bounds(&mut rig, "agent-banner").is_some(), "it folds away");
    rig.cx.simulate_click(changes, Modifiers::default());
    rig.cx.run_until_parked();
    assert!(rig.frame.read_with(rig.cx, |frame, _| frame.agent.notices[&Accounts].table.is_none()));
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-banner").is_none());
}

#[gpui::test]
fn what_leaves_takes_no_press_while_it_folds(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.cx.update(|window, _| window.activate_window());
    rig.cx.run_until_parked();
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    let keep = bounds(&mut rig, "agent-keep").unwrap().center();
    click(&mut rig, "agent-yes");
    let mut mutes = rig.requests.update(rig.cx, |requests, _| requests.keep_mutes());
    assert!(bounds(&mut rig, "agent-question").is_some(), "it folds away");
    rig.cx.simulate_click(keep, Modifiers::default());
    rig.cx.run_until_parked();
    assert_eq!((rig.shown(), mutes()), (vec!["first".to_owned(), "a".to_owned()], Vec::new()));
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-question").is_none());
}
