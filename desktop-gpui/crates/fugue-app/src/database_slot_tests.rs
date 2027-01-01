//! Which workspace the Database slot is for, driven on the real frame (FUG-530).

use std::time::Instant;

use fugue_store::{DbStatus, LinkState, SessionStore, Split};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::sidebar_tests::{self as side, click, listed, lists, seeded, selected, store, three, ALPHA, HOSTD};
use super::*;
use crate::frame::FrameInit;
use crate::{grid_keys, sample_data};

pub(super) fn demo(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx));
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id: "main", demo: true };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    cx.run_until_parked();
    (frame.unwrap(), cx)
}

/// The active slot shows this session, as after a click on it in the sidebar.
pub(super) fn show(frame: &Entity<AppFrame>, session: &str, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        assert!(frame.grid.set_session(slot, session));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

pub(super) fn press(cx: &mut VisualTestContext, rail: &'static str) {
    let at = cx.debug_bounds(rail).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

pub(super) fn workspace(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> String {
    frame.read_with(cx, |frame, cx| frame.database.read(cx).workspace_id().to_owned())
}

#[gpui::test]
fn the_slot_keeps_the_workspace_it_was_opened_from(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    // Not the first workspace, which is what is in view once no session is lit.
    show(&frame, "sess-claude-host", cx);
    press(cx, "rail-database");
    assert_eq!(workspace(&frame, cx), "ws-hostd");
    // Pressed again from inside the slot: no session to come from.
    press(cx, "rail-database");
    assert_eq!(workspace(&frame, cx), "ws-hostd");
}

#[gpui::test]
fn a_press_from_an_empty_slot_takes_the_session_focused_last(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, "sess-gemini-tokens", cx);
    frame.update(cx, |frame, cx| {
        let empty = frame.grid.split(frame.grid.active(), Split::Right).unwrap();
        assert!(frame.grid.focus(empty));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    press(cx, "rail-database");
    assert_eq!(workspace(&frame, cx), "ws-desktop");
}

/// A session the sidebar does not list, as one its filter hides: only its open pane knows where it is.
const HIDDEN: &str = "sess-hidden";

fn place(frame: &Entity<AppFrame>, workspace: &str, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.place_pane(HIDDEN, workspace, cx)));
    cx.run_until_parked();
}

/// Database shown beside the session, not opened from anywhere, as in a restored layout. The session stays active.
fn restore_database_beside(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        let other = frame.grid.split(slot, Split::Right).unwrap();
        frame.grid.open_kind(other, SlotKind::Database);
        assert!(frame.grid.focus(slot));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

fn stored(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<String> {
    frame.read_with(cx, |frame, _| frame.grid.database_workspace().map(str::to_owned))
}

#[gpui::test]
fn a_session_left_for_another_module_still_says_where_the_person_is(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, "sess-claude-host", cx);
    press(cx, "rail-inbox");
    press(cx, "rail-database");
    assert_eq!(workspace(&frame, cx), "ws-hostd");
    // The same session stands in when the held workspace is gone.
    frame.update(cx, |frame, cx| {
        frame.grid.set_database_workspace("ws-deleted");
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert_eq!(stored(&frame, cx).as_deref(), Some("ws-hostd"));
}

#[gpui::test]
fn a_session_the_sidebar_does_not_list_is_placed_by_its_pane(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, HIDDEN, cx);
    place(&frame, "ws-hostd", cx);
    press(cx, "rail-database");
    assert_eq!(workspace(&frame, cx), "ws-hostd");
}

#[gpui::test]
fn nothing_is_held_while_the_active_session_is_not_placed(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, HIDDEN, cx);
    restore_database_beside(&frame, cx);
    assert_eq!(stored(&frame, cx), None);
    place(&frame, "ws-hostd", cx);
    frame.update(cx, |frame, cx| frame.grid_changed(cx));
    cx.run_until_parked();
    assert_eq!(stored(&frame, cx).as_deref(), Some("ws-hostd"));
    assert_eq!(workspace(&frame, cx), "ws-hostd");
}

fn saved(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<String> {
    frame.read_with(cx, |frame, cx| frame.layout.read(cx).saved_database_workspace().map(str::to_owned))
}

#[gpui::test]
fn opening_from_a_session_not_placed_yet_holds_no_stand_in(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, HIDDEN, cx);
    // The slot's own session leaves it, so no session is active after this.
    press(cx, "rail-database");
    assert_eq!(stored(&frame, cx), None);
    // The person goes back to it beside Database, and the host tells where it is.
    frame.update(cx, |frame, cx| {
        let beside = frame.grid.split(frame.grid.active(), Split::Right).unwrap();
        frame.grid.open_kind(beside, SlotKind::Session);
        assert!(frame.grid.focus(beside));
        frame.grid_changed(cx);
    });
    show(&frame, HIDDEN, cx);
    place(&frame, "ws-hostd", cx);
    frame.update(cx, |frame, cx| frame.grid_changed(cx));
    cx.run_until_parked();
    assert_eq!(stored(&frame, cx).as_deref(), Some("ws-hostd"));
    // Also in the layout: the pass that stored it had saved the layout before that.
    assert_eq!(saved(&frame, cx).as_deref(), Some("ws-hostd"));
    assert_eq!(workspace(&frame, cx), "ws-hostd");
}

#[gpui::test]
fn a_deleted_workspace_is_replaced_by_the_one_shown(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, "sess-claude-host", cx);
    frame.update(cx, |frame, _| frame.grid.set_database_workspace("ws-deleted"));
    restore_database_beside(&frame, cx);
    assert_eq!(stored(&frame, cx).as_deref(), Some("ws-hostd"));
}

fn highlighted(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<String> {
    frame.read_with(cx, |frame, cx| frame.database_tree.read(cx).highlighted(cx).map(|key| key.to_string()))
}

/// The workspace of the slot and of the tree beside it.
fn both(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> (String, String) {
    (workspace(frame, cx), listed(frame, cx))
}

fn of_both(workspace: &str) -> (String, String) {
    (workspace.to_owned(), workspace.to_owned())
}

#[gpui::test]
fn a_lost_host_leaves_the_slot_and_the_tree_on_the_last_workspace(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    side::press(cx, "rail-database");
    click(cx, ALPHA);
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.report_link(LinkState::NotRunning, cx)));
    cx.run_until_parked();
    assert_eq!(both(&frame, cx), of_both(HOSTD));
    assert_eq!((selected(&frame, cx).as_deref(), highlighted(&frame, cx).as_deref()), (Some("c1"), Some("c:2:c1")));
    let database = store(&frame, cx);
    assert_eq!(database.read_with(cx, |store, _| store.state().list_status("").clone()), DbStatus::NotRead);
}

#[gpui::test]
fn a_host_that_lists_no_workspace_leaves_the_slot_and_the_tree_with_none(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    side::press(cx, "rail-database");
    click(cx, ALPHA);
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.report_workspaces(Vec::new(), cx)));
    cx.run_until_parked();
    assert_eq!(both(&frame, cx), of_both(""));
    assert!(cx.debug_bounds(ALPHA).is_none(), "nothing of the workspace that is gone stays to be pressed");
    assert_eq!((selected(&frame, cx), highlighted(&frame, cx)), (None, None));
    // What is listed without a workspace is the global connections, and a new one is made from there.
    lists(&frame, "", three(), cx);
    assert!(cx.debug_bounds(ALPHA).is_some());
    click(cx, "database-add");
    assert!(cx.debug_bounds("database-name").is_some());
    assert_eq!(both(&frame, cx), of_both(""));
}

#[gpui::test]
fn a_slot_that_is_opening_for_a_form_moves_once(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    cx.update(|window, _| window.activate_window());
    side::press(cx, "rail-database");
    // The slot is at rest on its start page: the form comes in over it.
    press(cx, "database-add");
    assert!(cx.debug_bounds("database-name").is_some());
    assert!(cx.debug_bounds("database-new").is_some(), "the start page is leaving");
    // The slot given to another module, the sidebar still on the connections.
    side::press(cx, "rail-inbox");
    side::press(cx, "rail-database");
    click(cx, "database-name");
    cx.simulate_keystrokes("escape");
    side::press(cx, "rail-inbox");
    press(cx, "database-add");
    assert!(frame.read_with(cx, |frame, _| !frame.switches.is_empty()), "the module moves in");
    assert!(cx.debug_bounds("database-name").is_some());
    assert!(cx.debug_bounds("database-new").is_none(), "and the page in it does not");
}
