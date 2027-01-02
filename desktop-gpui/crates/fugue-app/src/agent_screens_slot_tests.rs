//! Which slot a request gets on the real frame, the workspace it shows, and when nothing is opened or read.

use std::collections::BTreeMap;

use fugue_store::Split;
use gpui::TestAppContext;

use super::rig::*;
use super::*;

use SlotKind::{Accounts, Database, Empty, Inbox, Session, Vault};

/// The window on the session of `ws-hostd`, with a second slot that shows Database as it was opened from `ws-desktop`.
fn with_database_elsewhere<'a>(store: &Entity<fugue_store::SessionStore>, cx: &'a mut TestAppContext) -> Rig<'a> {
    let mut rig = open_window(store, "main", cx);
    rig.on_session("sess-gemini-tokens");
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        frame.split_slot(first, Split::Right, cx);
        frame.open_kind(Database, cx);
        frame.focus_slot(first, cx);
    });
    rig.on_session("sess-claude-host");
    assert_eq!(database_of(&mut rig), "ws-desktop");
    rig
}

/// The workspace the Database slot shows, which is also the one saved with the layout.
fn database_of(rig: &mut Rig<'_>) -> String {
    rig.frame.read_with(rig.cx, |frame, cx| {
        let shown = frame.database.read(cx).workspace_id().to_owned();
        assert_eq!(frame.database_tree.read(cx).workspace_id(), shown, "the tree beside the slot");
        assert_eq!(frame.layout.read(cx).saved_database_workspace(), Some(shown.as_str()));
        shown
    })
}

#[gpui::test]
fn an_open_slot_goes_to_the_requests_workspace(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = with_database_elsewhere(&store, cx);
    let board = rig.board::<DATABASE>();
    rig.arrive(AgentRequest { screen: "example.database".into(), ..request("a", "ws-hostd") });
    assert_eq!(database_of(&mut rig), "ws-hostd");
    assert_eq!(board.read_with(rig.cx, |board, _| board.shown.clone()), ["a"]);
}

#[gpui::test]
fn a_slot_with_unsaved_work_stays_in_its_workspace_until_a_yes(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = with_database_elsewhere(&store, cx);
    let board = rig.board::<DATABASE>();
    board.update(rig.cx, |board, _| board.unsaved = true);
    rig.arrive(AgentRequest { screen: "example.database".into(), ..request("a", "ws-hostd") });
    assert_eq!(
        (database_of(&mut rig), rig.asking()),
        ("ws-desktop".to_owned(), vec![("a".to_owned(), AskReason { unsaved: true, saved_item: false, elsewhere: false })])
    );
    rig.answer("a", true);
    assert_eq!(database_of(&mut rig), "ws-hostd");
    assert_eq!(board.read_with(rig.cx, |board, _| board.shown.clone()), ["a"]);
}

#[gpui::test]
fn a_question_moves_nothing_so_a_no_leaves_the_slot_in_its_workspace(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = with_database_elsewhere(&store, cx);
    let board = rig.board::<DATABASE>();
    // A draft for a saved item the session did not open, of the workspace the slot is not on.
    let asked = |id: &str| AgentRequest { screen: "example.database".into(), ..draft(id, "ws-hostd", Some("7"), false) };
    rig.arrive(asked("a"));
    assert_eq!((database_of(&mut rig), rig.asking().len()), ("ws-desktop".to_owned(), 1));
    rig.answer("a", false);
    assert_eq!((database_of(&mut rig), rig.held()), ("ws-desktop".to_owned(), 0));
    rig.arrive(asked("b"));
    rig.answer("b", true);
    assert_eq!(database_of(&mut rig), "ws-hostd");
    assert_eq!(board.read_with(rig.cx, |board, _| board.shown.clone()), ["b"]);
}

#[gpui::test]
fn a_slot_made_for_a_question_has_its_modules_own_opening(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    let mut reads = rig.store.update(rig.cx, |store, cx| store.gate_demo_counting(cx));
    rig.store.update(rig.cx, |store, cx| store.report_vault("unlocked", cx));
    rig.cx.run_until_parked();
    let _board = rig.board::<VAULT>();
    reads.take();
    rig.arrive(AgentRequest { screen: "example.vault".into(), ..draft("a", "ws-hostd", Some("7"), false) });
    let vault = rig.frame.read_with(rig.cx, |frame, cx| frame.vault_slot.read(cx).workspace_id().map(str::to_owned));
    assert_eq!((rig.asking().len(), vault.as_deref(), reads.take()), (1, Some("ws-hostd"), 1));
}

#[gpui::test]
fn a_slot_opened_for_a_card_gets_the_cards_workspace(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    let (_vault, _code) = (rig.board::<VAULT>(), rig.board::<CODE>());
    rig.press(AgentRequest { screen: "example.vault".into(), ..request("v", "ws-desktop") });
    let vault = rig.frame.read_with(rig.cx, |frame, cx| frame.vault_slot.read(cx).workspace_id().map(str::to_owned));
    assert_eq!(vault.as_deref(), Some("ws-desktop"));
    rig.press(AgentRequest { screen: "example.code".into(), ..request("c", "ws-desktop") });
    let code = rig.frame.read_with(rig.cx, |frame, _| frame.grid.code().shown().map(str::to_owned));
    assert_eq!(code.as_deref(), Some("ws-desktop"));
}

#[gpui::test]
fn with_load_on_click_nothing_is_read_before_the_click(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    let mut reads = rig.store.update(rig.cx, |store, cx| store.gate_demo_counting(cx));
    rig.store.update(rig.cx, |store, cx| store.report_vault("unlocked", cx));
    rig.cx.run_until_parked();
    let board = rig.board::<VAULT>();
    reads.take();
    rig.arrive(AgentRequest { screen: "example.vault".into(), load: AgentLoad::OnClick, ..request("a", "ws-hostd") });
    assert_eq!((board.read_with(rig.cx, |board, _| board.shown.clone()), reads.take()), (vec!["a".to_owned()], 0));
    rig.arrive(AgentRequest { screen: "example.vault".into(), ..request("b", "ws-hostd") });
    assert_eq!(reads.take(), 1);
}

#[gpui::test]
fn with_the_active_column_full_the_slot_opens_where_another_has_room(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        let middle = frame.grid.split(first, Split::Right).unwrap();
        frame.grid.split(middle, Split::Right).unwrap();
        frame.grid.split(first, Split::Down).unwrap();
        for (slot, kind) in frame.grid.slots().into_iter().filter(|slot| slot.id != first).zip([Inbox, Vault, Database, SlotKind::Code]) {
            let _ = frame.grid.open_kind(slot.id, kind);
        }
        frame.grid.focus(first);
        frame.grid_changed(cx);
    });
    let (active, before) = (rig.active(), rig.kinds().len());
    assert!(!rig.kinds().contains(&Empty), "no slot is free");
    let watched = rig.workspace_shown();
    rig.arrive(request("a", &watched));
    assert_eq!((rig.kinds().len(), rig.shown(), rig.active()), (before + 1, vec!["a".to_owned()], active));
    assert!(rig.said().is_empty());
}

#[gpui::test]
fn a_maximized_grid_restored_in_time_gives_the_request_its_slot(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.change(|frame, cx| {
        let first = frame.grid.active();
        frame.split_slot(first, Split::Right, cx);
        frame.focus_slot(first, cx);
        frame.toggle_maximize(first, cx);
    });
    rig.arrive(request("a", "ws-hostd"));
    assert!(rig.shown().is_empty());
    rig.change(|frame, cx| frame.toggle_maximize(frame.grid.active(), cx));
    assert_eq!((rig.kinds(), rig.shown()), (vec![Session, Accounts], vec!["a".to_owned()]));
    assert_eq!(rig.said(), [crate::agent_slot::RESTORE_SLOT]);
}

#[gpui::test]
fn a_kind_the_grid_refuses_leaves_no_empty_slot(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    let _board = rig.board::<REFUSED>();
    rig.arrive(AgentRequest { screen: "example.refused".into(), ..request("a", "ws-hostd") });
    assert_eq!(rig.kinds(), [Session]);
}

#[gpui::test]
fn a_screen_in_a_slot_this_version_does_not_draw_is_said_to_be_unknown(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    let _board = rig.board::<UNDRAWN>();
    rig.arrive(AgentRequest { screen: "example.undrawn".into(), ..request("a", "ws-hostd") });
    assert_eq!((rig.kinds(), rig.held(), rig.said()), (vec![Session], 0, vec![UNKNOWN.to_owned()]));
}

#[gpui::test]
fn nothing_is_watched_while_the_saved_layout_is_still_to_come(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.await_stored(cx)));
    assert_eq!(rig.watched(), None, "a request could open a slot and give the restore up");
    rig.arrive(request("early", "ws-hostd"));
    assert_eq!((rig.kinds(), rig.held()), (vec![Session], 0));
    // Nothing is stored: no grid change follows, and the watch starts all the same.
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.report_nothing_stored(cx)));
    assert_eq!(rig.watched().as_deref(), Some("ws-hostd"));
}

#[gpui::test]
fn a_layout_read_that_fails_holds_back_the_placing_and_not_the_watch(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = with_database_elsewhere(&store, cx);
    let board = rig.board::<DATABASE>();
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.await_stored(cx)));
    assert_eq!(rig.watched(), None);
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.report_read_failed(cx)));
    assert_eq!(rig.watched().as_deref(), Some("ws-hostd"), "a failed read keeps the window unwatched");
    let settled = |rig: &mut Rig<'_>| rig.frame.read_with(rig.cx, |frame, cx| frame.layout.read(cx).restore_settled());

    // A slot that is open already is used.
    rig.arrive(AgentRequest { screen: "example.database".into(), ..request("a", "ws-hostd") });
    assert_eq!(board.read_with(rig.cx, |board, _| board.shown.clone()), ["a"]);
    // One that is not is not opened, although the grid has room: the change would give the stored layout up.
    let other = BTreeMap::from([("id".to_owned(), "2".to_owned())]);
    rig.arrive(AgentRequest { target: other, ..request("b", "ws-hostd") });
    assert_eq!((rig.kinds(), rig.shown(), rig.held()), (vec![Session, Database], Vec::new(), 1));
    // There is room that only the user may use: they are told what to open, once.
    let open = crate::agent_slot::open_words("Accounts").to_string();
    assert_eq!(rig.said(), std::slice::from_ref(&open));
    rig.change(|_, cx| cx.notify());
    assert_eq!(rig.said(), [open]);
    assert!(!settled(&mut rig), "a request gave the stored layout up");

    // The user's own press is a change they make.
    rig.press(request("card", "ws-hostd"));
    assert_eq!((rig.kinds(), rig.shown()), (vec![Session, Accounts, Database], vec!["b".to_owned(), "card".to_owned()]));
    assert!(settled(&mut rig));
}

#[gpui::test]
fn a_full_grid_is_said_while_the_restore_is_unsettled_too(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.change(fill);
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.await_stored(cx)));
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.report_read_failed(cx)));
    let watched = rig.workspace_shown();
    // A press of the module would take a slot that holds something, so closing one is what is said.
    rig.arrive(request("a", &watched));
    assert_eq!((rig.held(), rig.said()), (1, vec![crate::agent_slot::CLOSE_SLOT.to_owned()]));
}

#[gpui::test]
fn opening_what_is_named_shows_the_request_that_waits_on_an_unsettled_restore(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.await_stored(cx)));
    rig.change(|frame, cx| frame.layout.clone().update(cx, |layout, cx| layout.report_read_failed(cx)));
    let watched = rig.workspace_shown();
    rig.arrive(request("a", &watched));
    assert_eq!(rig.said(), [crate::agent_slot::open_words("Accounts").to_string()]);
    rig.change(|frame, cx| frame.rail_pressed(Accounts, cx));
    assert_eq!((rig.shown(), rig.held()), (vec!["a".to_owned()], 0));
}

#[gpui::test]
fn a_card_the_user_pressed_opens_as_a_press_does(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.cx.update(|window, _| window.activate_window());
    let writing = rig.active();
    rig.requests.update(rig.cx, |requests, cx| requests.open_request("card", "ws-hostd", cx));
    rig.press(request("card", "ws-hostd"));
    assert_eq!((rig.kinds(), rig.shown()), (vec![Session, Accounts], vec!["card".to_owned()]));
    let opened = rig.active();
    assert_ne!(opened, writing, "the slot the user asked for is the active one");
    assert!(rig.frame.update_in(rig.cx, |frame, window, cx| frame.slot_holds_focus(opened, window, cx)));
}

#[gpui::test]
fn a_card_pressed_with_a_full_grid_takes_the_active_slot(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.change(fill);
    let (active, count) = (rig.active(), rig.kinds().len());
    let watched = rig.workspace_shown();
    rig.press(request("card", &watched));
    assert_eq!((rig.shown(), rig.kinds().len(), rig.active()), (vec!["card".to_owned()], count, active));
    assert_eq!(rig.kinds()[0], Accounts);
    assert!(rig.said().is_empty());
}
