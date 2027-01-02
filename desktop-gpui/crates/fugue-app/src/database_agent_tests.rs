//! An agent's request for the connection form on the real frame (FUG-520): what is read for it, the workspace it
//! would move the slot to, and a lock. The form's own rules are tested in the module.

use std::collections::BTreeMap;

use fugue_store::{
    AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentScreen, AgentStore, AgentValue, AskReason, DatabaseCommand,
    DbNodeContent, DbNodeKey,
};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::sidebar_tests::{conn, lists, seeded, store, three, DESKTOP, HOSTD};
use super::tests::show;
use crate::agent_screens::rig::request;
use crate::frame::AppFrame;

const C1: &str = "c1";

fn requests(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Entity<AgentStore> {
    let requests = frame.read_with(cx, |frame, cx| frame.window_state.read(cx).agent().clone());
    requests.update(cx, |requests, cx| requests.on_test_clock(1_000, cx));
    requests
}

/// A draft of a new host for the saved connection `id`.
fn draft(workspace: &str, id: &str, load: AgentLoad) -> AgentRequest {
    let host = AgentField {
        name: "host".into(),
        label: "Host".into(),
        kind: AgentFieldKind::Text,
        role: AgentFieldRole::Endpoint,
        syntax: String::new(),
        value: AgentValue::Text("db.acme.test".into()),
    };
    AgentRequest {
        screen: "database.connection".into(),
        target: BTreeMap::from([("id".to_owned(), id.to_owned())]),
        draft: vec![host],
        load,
        opened_by_session: true,
        ..request("r1", workspace)
    }
}

fn arrive(frame: &Entity<AppFrame>, request: AgentRequest, cx: &mut VisualTestContext) {
    requests(frame, cx).update(cx, |requests, cx| requests.report(request, cx));
    cx.run_until_parked();
}

fn sent(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<DatabaseCommand> {
    store(frame, cx).update(cx, |store, _| store.fake_sent())
}

/// The connection and what the form holds.
fn form(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> (Option<String>, bool) {
    frame.read_with(cx, |frame, cx| {
        let slot = frame.database.read(cx);
        (slot.open_connection(cx).map(|(_, id)| id), slot.holds("host", cx).is_some())
    })
}

fn reaches_a_server(command: &DatabaseCommand) -> bool {
    matches!(command, DatabaseCommand::Node { .. } | DatabaseCommand::Test { .. } | DatabaseCommand::Refresh { .. })
}

/// The user has the connection unfolded, its databases read.
fn unfold(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> DbNodeKey {
    let key = DbNodeKey::Connection { id: C1.into() };
    let database = store(frame, cx);
    database.update(cx, |store, cx| {
        store.open(HOSTD, &key, cx);
        store.fake(|state| state.fake_node(HOSTD, &key, Ok(DbNodeContent::Databases(Vec::new()))), cx);
    });
    cx.run_until_parked();
    key
}

fn open_of(frame: &Entity<AppFrame>, key: &DbNodeKey, cx: &mut VisualTestContext) -> bool {
    store(frame, cx).read_with(cx, |store, _| store.state().is_open(HOSTD, key))
}

#[gpui::test]
fn a_request_fills_the_form_and_asks_no_server(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    let node = unfold(&frame, cx);
    sent(&frame, cx);
    arrive(&frame, draft(HOSTD, C1, AgentLoad::Auto), cx);
    assert_eq!(form(&frame, cx), (Some(C1.to_owned()), true));
    let asked = sent(&frame, cx);
    assert!(asked.iter().any(|command| matches!(command, DatabaseCommand::List { .. })), "the list is the Fugue host's");
    assert!(!asked.iter().any(reaches_a_server));
    // That list says the connection changed: what was unfolded folds, and is not read.
    let mut changed = three();
    changed[0].host = "moved.acme.test".into();
    lists(&frame, HOSTD, changed, cx);
    assert!(!sent(&frame, cx).iter().any(reaches_a_server));
    assert!(!open_of(&frame, &node, cx));
}

#[gpui::test]
fn a_request_to_load_on_a_click_reads_nothing(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    let node = unfold(&frame, cx);
    sent(&frame, cx);
    arrive(&frame, draft(HOSTD, C1, AgentLoad::OnClick), cx);
    assert_eq!(form(&frame, cx), (Some(C1.to_owned()), true));
    assert!(!sent(&frame, cx).iter().any(|command| reaches_a_server(command) || matches!(command, DatabaseCommand::List { .. })));
    assert!(open_of(&frame, &node, cx));
}

#[gpui::test]
fn a_list_the_user_reads_still_reads_what_they_unfolded(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    let node = unfold(&frame, cx);
    arrive(&frame, draft(HOSTD, C1, AgentLoad::Auto), cx);
    // Its answer is taken, and the next read is the user's.
    lists(&frame, HOSTD, three(), cx);
    sent(&frame, cx);
    let mut changed = three();
    changed[0].host = "moved.acme.test".into();
    lists(&frame, HOSTD, changed, cx);
    assert!(sent(&frame, cx).iter().any(reaches_a_server));
    assert!(open_of(&frame, &node, cx));
}

#[gpui::test]
fn a_request_from_another_workspace_is_asked_before_the_slot_moves(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        let other = frame.grid.split(slot, fugue_store::Split::Right).unwrap();
        frame.grid.open_kind(other, fugue_store::SlotKind::Database);
        assert!(frame.grid.focus(slot));
        frame.grid.set_database_workspace(HOSTD);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    show(&frame, "sess-gemini-tokens", cx);
    let shown = |frame: &Entity<AppFrame>, cx: &mut VisualTestContext| {
        frame.read_with(cx, |frame, cx| frame.database.read(cx).workspace_id().to_owned())
    };
    assert_eq!(shown(&frame, cx), HOSTD);
    lists(&frame, DESKTOP, vec![conn("d1", "delta")], cx);
    arrive(&frame, draft(DESKTOP, "d1", AgentLoad::Auto), cx);
    let requests = requests(&frame, cx);
    let asked: Vec<AskReason> = requests.read_with(cx, |requests, _| requests.asking().map(|(_, reason)| reason).collect());
    assert_eq!(asked, [AskReason { unsaved: false, saved_item: false, elsewhere: true }]);
    assert_eq!((shown(&frame, cx).as_str(), form(&frame, cx)), (HOSTD, (None, false)));
    requests.update(cx, |requests, cx| assert!(requests.accept("r1", cx)));
    cx.run_until_parked();
    assert_eq!((shown(&frame, cx).as_str(), form(&frame, cx)), (DESKTOP, (Some("d1".to_owned()), true)));
}

#[gpui::test]
fn a_slot_made_for_a_request_starts_on_its_workspace(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    // No slot and no tree beside it, and the slot last showed another workspace, whose list was never read.
    frame.update(cx, |frame, cx| {
        frame.grid.set_database_workspace(DESKTOP);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    sent(&frame, cx);
    arrive(&frame, draft(HOSTD, C1, AgentLoad::Auto), cx);
    assert_eq!(requests(&frame, cx).read_with(cx, |requests, _| requests.asking().count()), 0);
    assert_eq!(form(&frame, cx), (Some(C1.to_owned()), true));
    let other = |command: &DatabaseCommand| matches!(command, DatabaseCommand::List { workspace_id, .. } if workspace_id == DESKTOP);
    assert!(!sent(&frame, cx).iter().any(other), "no list of another workspace is read for a request");
}

#[gpui::test]
fn a_lock_leaves_nothing_of_a_request_in_the_form(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    let session = frame.read_with(cx, |frame, _| frame.store.clone());
    // Nothing is handed out before the first status, so a lock is a change after one.
    session.update(cx, |store, cx| store.report_vault("unlocked", cx));
    cx.run_until_parked();
    arrive(&frame, draft(HOSTD, C1, AgentLoad::Auto), cx);
    assert_eq!(form(&frame, cx).0.as_deref(), Some(C1));
    session.update(cx, |store, cx| store.report_vault("locked", cx));
    cx.run_until_parked();
    assert_eq!(form(&frame, cx), (None, false));
}
