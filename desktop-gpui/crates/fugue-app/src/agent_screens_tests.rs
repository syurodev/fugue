//! A made-up screen on the real frame: which workspace is watched, what a request opens and what it leaves alone.

use std::collections::BTreeMap;
use std::time::Duration;

use fugue_store::{Split, WINDOW_IDS};
use gpui::TestAppContext;

use super::rig::*;
use super::*;
use crate::agent_slot::{CLOSE_SLOT, RESTORE_SLOT};
use crate::sample_data;

use SlotKind::{Accounts, Empty, Session};

const UNSAVED: AskReason = AskReason { unsaved: true, saved_item: false, elsewhere: false };
const SAVED_ITEM: AskReason = AskReason { unsaved: false, saved_item: true, elsewhere: false };

#[gpui::test]
fn the_watch_follows_the_workspace_of_the_session_the_person_is_on(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    assert_eq!(rig.workspace_shown(), "ws-hostd");
    rig.on_session("sess-gemini-tokens");
    assert_eq!(rig.workspace_shown(), "ws-desktop");
    // A request of the one left behind is of no use any more.
    rig.arrive(request("old", "ws-hostd"));
    assert!(rig.shown().is_empty() && rig.held() == 0);
    assert_eq!(rig.kinds(), [Session]);
    // From a slot with no session, the person is still where they came from.
    rig.change(|frame, cx| frame.split_slot(frame.grid.active(), Split::Right, cx));
    assert_eq!(rig.workspace_shown(), "ws-desktop");
}

#[gpui::test]
fn a_request_opens_its_slot_beside_and_takes_neither_the_keyboard_nor_the_active_slot(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.cx.update(|window, _| window.activate_window());
    rig.frame.update_in(rig.cx, |frame, window, cx| frame.focus_active_slot(window, cx));
    rig.cx.run_until_parked();
    let writing = rig.active();
    let composer = rig.frame.read_with(rig.cx, |frame, cx| frame.slot_composer(writing).unwrap().read(cx).input_focus(cx));
    assert!(rig.cx.update(|window, _| composer.is_focused(window)), "the caret is not in the composer");
    rig.change(|frame, cx| frame.toggle_sidebar(cx));

    rig.arrive(request("a", "ws-hostd"));
    assert_eq!(rig.kinds(), [Session, Accounts]);
    assert_eq!(rig.shown(), ["a"]);
    assert_eq!(rig.active(), writing);
    assert!(rig.cx.update(|window, _| composer.is_focused(window)), "the request took the caret");
    assert!(!rig.frame.read_with(rig.cx, |frame, _| frame.sidebar_open), "what was hidden stays hidden");
    assert_eq!(rig.held(), 0);

    // The slot is there: the next one changes nothing of the grid.
    rig.arrive(request("b", "ws-hostd"));
    assert_eq!((rig.kinds(), rig.shown()), (vec![Session, Accounts], vec!["a".to_owned(), "b".to_owned()]));
}

#[gpui::test]
fn an_empty_slot_is_used_before_the_grid_is_split(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        frame.split_slot(first, Split::Right, cx);
        frame.focus_slot(first, cx);
    });
    let active = rig.active();
    rig.arrive(request("a", "ws-hostd"));
    assert_eq!((rig.kinds(), rig.active()), (vec![Session, Accounts], active));
}

#[gpui::test]
fn an_empty_slot_that_holds_the_keyboard_is_left_to_it(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.cx.update(|window, _| window.activate_window());
    rig.change(|frame, cx| frame.split_slot(frame.grid.active(), Split::Right, cx));
    let empty = rig.active();
    rig.frame.update_in(rig.cx, |frame, window, cx| frame.focus_active_slot(window, cx));
    rig.cx.run_until_parked();
    rig.arrive(request("a", "ws-hostd"));
    assert_eq!((rig.kinds(), rig.active()), (vec![Session, Empty, Accounts], empty));
    assert!(rig.frame.update_in(rig.cx, |frame, window, cx| frame.slot_holds_focus(empty, window, cx)));
}

#[gpui::test]
fn unsaved_work_is_not_touched_without_a_yes(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.unsaved(true);
    rig.arrive(request("open", "ws-hostd"));
    assert!(rig.shown().is_empty(), "not even an open goes over unsaved edits");
    assert_eq!((rig.kinds(), rig.asking()), (vec![Session, Accounts], vec![("open".to_owned(), UNSAVED)]));
    // Saved meanwhile: still a question, nothing appears on its own.
    rig.unsaved(false);
    rig.change(|frame, cx| frame.grid_changed(cx));
    assert!(rig.shown().is_empty());
}

#[gpui::test]
fn a_saved_item_the_session_did_not_open_is_asked_about_before_it_is_filled(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(draft("saved", "ws-hostd", Some("7"), false));
    assert_eq!((rig.shown(), rig.asking()), (Vec::new(), vec![("saved".to_owned(), SAVED_ITEM)]));
    rig.arrive(draft("own", "ws-hostd", Some("8"), true));
    // The user saves; then the next one may be filled.
    rig.unsaved(false);
    rig.arrive(draft("new", "ws-hostd", None, false));
    rig.unsaved(false);
    // An open fills nothing.
    rig.arrive(AgentRequest { target: BTreeMap::from([("id".to_owned(), "9".to_owned())]), ..request("look", "ws-hostd") });
    assert_eq!(rig.shown(), ["own", "new", "look"]);
    rig.change(|frame, cx| {
        let slot = frame.grid.slots().into_iter().find(|slot| slot.kind == Accounts).unwrap().id;
        frame.close_slot(slot, cx);
    });
    assert_eq!(rig.held(), 1, "the question still waits, and its slot stays closed");
    assert_eq!(rig.kinds(), [Session]);
}

#[gpui::test]
fn the_first_of_two_that_wait_for_one_screen_is_filled_before_the_second_is_decided(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        frame.split_slot(first, Split::Right, cx);
        frame.focus_slot(first, cx);
        frame.toggle_maximize(first, cx);
    });
    rig.arrive(draft("one", "ws-hostd", None, false));
    rig.arrive(AgentRequest { target: BTreeMap::from([("id".to_owned(), "2".to_owned())]), ..draft("two", "ws-hostd", None, false) });
    assert_eq!((rig.held(), rig.shown()), (2, Vec::new()));
    rig.change(|frame, cx| frame.toggle_maximize(frame.grid.active(), cx));
    assert_eq!(rig.shown(), ["one"]);
    let both = AskReason { unsaved: true, saved_item: true, elsewhere: false };
    assert_eq!(rig.asking(), [("two".to_owned(), both)], "the draft of the first is not saved");
}

#[gpui::test]
fn with_no_room_nothing_is_replaced_and_the_request_gets_the_room_that_is_made(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.change(fill);
    let full = rig.kinds();
    assert_eq!(full.len(), 6);
    assert!(!full.contains(&Empty) && !full.contains(&Accounts));
    let watched = rig.workspace_shown();
    rig.arrive(request("a", &watched));
    assert_eq!((rig.kinds(), rig.shown(), rig.held()), (full.clone(), Vec::new(), 1));
    rig.change(|frame, cx| frame.grid_changed(cx));
    assert_eq!(rig.said(), [CLOSE_SLOT], "said once, whatever changes meanwhile");
    // The user makes room: the request is still there and goes to its screen.
    rig.change(|frame, cx| {
        let last = frame.grid.slots()[5].id;
        frame.close_slot(last, cx);
    });
    assert_eq!((rig.shown(), rig.held()), (vec!["a".to_owned()], 0));
}

#[gpui::test]
fn a_maximized_slot_stays_and_a_request_nobody_made_room_for_runs_out(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        frame.split_slot(first, Split::Right, cx);
        frame.focus_slot(first, cx);
        assert!(frame.grid.toggle_maximize(first));
        frame.grid_changed(cx);
    });
    rig.arrive(AgentRequest { expires_at_ms: 1_500, ..request("a", "ws-hostd") });
    assert_eq!((rig.kinds(), rig.shown(), rig.held()), (vec![Session, Empty], Vec::new(), 1));
    assert_eq!(rig.said(), [RESTORE_SLOT]);
    rig.cx.executor().advance_clock(Duration::from_secs(1));
    rig.cx.run_until_parked();
    assert_eq!(rig.held(), 0);
    rig.change(|frame, cx| {
        frame.grid.toggle_maximize(frame.grid.active());
        frame.grid_changed(cx);
    });
    assert!(rig.shown().is_empty(), "an expired request is never shown");
}

#[gpui::test]
fn what_waits_without_room_is_said_once_and_again_only_a_minute_later(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        frame.split_slot(first, Split::Right, cx);
        frame.focus_slot(first, cx);
        frame.toggle_maximize(first, cx);
    });
    let one = |id: &str, expires_at_ms| {
        let target = BTreeMap::from([("id".to_owned(), id.to_owned())]);
        AgentRequest { target, expires_at_ms, ..request(id, "ws-hostd") }
    };
    for n in 0..10 {
        rig.arrive(one(&n.to_string(), 600_000));
    }
    assert_eq!((rig.held(), rig.said().len()), (10, 1));
    // The time is set ahead, not waited out: a minute of the demo's own timers is long work.
    let later = |rig: &mut Rig<'_>, now_ms| {
        rig.requests.update(rig.cx, |requests, cx| requests.on_test_clock(now_ms, cx));
        rig.change(|frame, cx| frame.grid_changed(cx));
    };
    // Nothing waits any more, and the next one comes within the minute: nothing is said.
    rig.requests.update(rig.cx, |requests, cx| {
        for n in 0..10 {
            requests.take(&n.to_string(), cx);
        }
    });
    rig.cx.run_until_parked();
    assert_eq!(rig.held(), 0);
    rig.arrive(one("soon", 600_000));
    assert_eq!(rig.said().len(), 1);
    // A minute after the first notice the one that still waits is told about.
    later(&mut rig, 62_000);
    assert_eq!(rig.said(), [RESTORE_SLOT, RESTORE_SLOT]);
    // While it goes on waiting, no more.
    later(&mut rig, 200_000);
    rig.arrive(one("more", 600_000));
    assert_eq!(rig.said().len(), 2);
}

#[gpui::test]
fn after_a_lock_the_next_one_without_room_is_said_again(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.store.update(rig.cx, |store, cx| {
        store.gate_demo(cx);
        store.report_vault("unlocked", cx);
    });
    rig.cx.run_until_parked();
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        frame.split_slot(first, Split::Right, cx);
        frame.focus_slot(first, cx);
        frame.toggle_maximize(first, cx);
    });
    let lasting = |id: &str| AgentRequest { expires_at_ms: 600_000, ..request(id, "ws-hostd") };
    rig.arrive(lasting("a"));
    assert_eq!(rig.said(), [RESTORE_SLOT]);
    for state in ["locked", "unlocked"] {
        rig.store.update(rig.cx, |store, cx| store.report_vault(state, cx));
        rig.cx.run_until_parked();
    }
    assert_eq!(rig.held(), 0);
    rig.requests.update(rig.cx, |requests, cx| requests.on_test_clock(62_000, cx));
    rig.arrive(lasting("b"));
    assert_eq!(rig.said(), [RESTORE_SLOT, RESTORE_SLOT]);
}

#[gpui::test]
fn a_full_grid_with_a_maximized_slot_still_needs_a_slot_closed(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.change(fill);
    rig.change(|frame, cx| frame.toggle_maximize(frame.grid.active(), cx));
    let watched = rig.workspace_shown();
    rig.arrive(request("a", &watched));
    assert_eq!(rig.said(), [CLOSE_SLOT]);
}

#[gpui::test]
fn a_screen_this_app_does_not_have_is_dropped_and_said_and_so_is_a_request_that_is_gone(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(AgentRequest { screen: "example.other".into(), ..request("a", "ws-hostd") });
    assert_eq!((rig.kinds(), rig.held(), rig.said()), (vec![Session], 0, vec![UNKNOWN.to_owned()]));
    rig.requests.update(rig.cx, |requests, cx| requests.report_gone("req-1", cx));
    rig.cx.run_until_parked();
    assert_eq!(rig.said().last().map(String::as_str), Some(GONE));
}

#[gpui::test]
fn each_window_watches_and_takes_its_own(cx: &mut TestAppContext) {
    let store = demo(cx);
    let (first, second) = {
        let rig = open_window(&store, "main", cx);
        (rig.frame.clone(), rig.requests.clone())
    };
    let first_requests = first.read_with(cx, |frame, cx| frame.window_state.read(cx).agent().clone());
    let mut other = open_window(&store, WINDOW_IDS[1], cx);
    other.on_session("sess-gemini-tokens");
    assert_eq!(other.workspace_shown(), "ws-desktop");
    assert_ne!(first_requests.read_with(other.cx, |requests, _| requests.watched().map(str::to_owned)), other.watched());
    assert_ne!(second.entity_id(), other.requests.entity_id());
    other.arrive(request("b", "ws-desktop"));
    assert_eq!(other.shown(), ["b"]);
    let untouched = first.read_with(other.cx, |frame, _| frame.grid.slots().len());
    assert_eq!(untouched, 1);
}

#[gpui::test]
fn a_workspace_the_host_stops_listing_is_no_longer_watched(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.unsaved(true);
    rig.arrive(request("a", "ws-hostd"));
    assert_eq!(rig.held(), 1);
    let left: Vec<_> = sample_data::workspaces().into_iter().map(|(ws, _)| ws).filter(|ws| ws.id != "ws-hostd").collect();
    rig.store.update(rig.cx, |store, cx| store.report_workspaces(left, cx));
    rig.cx.run_until_parked();
    let first = rig.store.read_with(rig.cx, |store, _| store.tree().workspaces()[0].id.clone());
    assert_ne!(first, "ws-hostd");
    assert_eq!((rig.watched(), rig.held()), (Some(first), 0));
    rig.store.update(rig.cx, |store, cx| store.report_workspaces(Vec::new(), cx));
    rig.cx.run_until_parked();
    assert_eq!(rig.watched(), None);
}

#[gpui::test]
fn a_vault_lock_drops_what_was_asked_and_watches_nothing(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.store.update(rig.cx, |store, cx| {
        store.gate_demo(cx);
        store.report_vault("unlocked", cx);
    });
    rig.cx.run_until_parked();
    rig.arrive(request("a", "ws-hostd"));
    rig.unsaved(true);
    rig.arrive(request("b", "ws-hostd"));
    assert_eq!((rig.shown(), rig.held()), (vec!["a".to_owned()], 1));
    rig.store.update(rig.cx, |store, cx| store.report_vault("locked", cx));
    rig.cx.run_until_parked();
    assert_eq!((rig.watched(), rig.held()), (None, 0));
    assert_eq!(rig.editor.read_with(rig.cx, |editor, _| (editor.locked, editor.shown.len())), (1, 0));
    rig.arrive(request("c", "ws-hostd"));
    assert_eq!(rig.held(), 0);
    rig.store.update(rig.cx, |store, cx| store.report_vault("unlocked", cx));
    rig.cx.run_until_parked();
    assert_eq!(rig.watched().as_deref(), Some("ws-hostd"));
}

/// The host made it in a state of the vault the app has not read: the screens are locked for the change first, and
/// only then is the request handed over, or the lock would empty what it filled.
#[gpui::test]
fn a_request_made_after_a_change_of_the_vault_is_shown_after_the_screens_are_locked(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    // A link that takes the read of the status: with none, what waits for it is dropped.
    let _reads = rig.store.update(rig.cx, |store, cx| {
        let reads = store.gate_demo_counting(cx);
        store.report_vault_of("unlocked", "one", 1, cx);
        reads
    });
    rig.cx.run_until_parked();
    let mut stamped = request("a", "ws-hostd");
    stamped.vault = ("one".to_owned(), 2);
    rig.arrive(stamped);
    assert!(rig.shown().is_empty() && rig.held() == 0, "nothing until the status is read");
    rig.store.update(rig.cx, |store, cx| store.report_vault_of("unlocked", "one", 2, cx));
    rig.cx.run_until_parked();
    let locked = rig.editor.read_with(rig.cx, |editor, _| editor.locked);
    assert_eq!((locked, rig.shown()), (1, vec!["a".to_owned()]));
}
