//! The workspace-configuration store's events and refusals. Run on the GPUI test context.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_hostlink::pb::workspace as pb;
use fugue_hostlink::{
    Command, Decision, RpcFailure, SaveOutcome, WorkspaceConfigCommand, WorkspaceConfigUpdate, WorkspaceDetail, WorkspaceSummary,
};
use gpui::{AppContext as _, TestAppContext};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::workspace_config::{WorkspaceConfigEvent, WorkspaceConfigStore};
use crate::workspace_config_model::Op;

type Sent = UnboundedReceiver<Command>;

/// A store whose commands wait in the receiver, or, with no host, go nowhere.
fn watch(
    host: bool,
    cx: &mut TestAppContext,
) -> (gpui::Entity<WorkspaceConfigStore>, Rc<RefCell<Vec<WorkspaceConfigEvent>>>, Option<Sent>) {
    let (handle, sent) = if host {
        let (handle, sent) = fugue_hostlink::Handle::watched();
        (Some(handle), Some(sent))
    } else {
        (None, None)
    };
    let store = cx.new(|_| WorkspaceConfigStore::new(handle));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&store, move |_, event: &WorkspaceConfigEvent, _| seen.borrow_mut().push(*event)).detach());
    (store, events, sent)
}

fn detail(hash: &str, pending: bool) -> Box<WorkspaceDetail> {
    let policy_diff = if pending { vec![pb::PolicyDiffEntry { key: "tools.shell".into(), ..Default::default() }] } else { Vec::new() };
    let wire =
        pb::Workspace { id: "w".into(), config_hash: hash.into(), pending_policy_confirmation: pending, policy_diff, ..Default::default() };
    Box::new(WorkspaceDetail::try_from(wire).unwrap())
}

fn apply(store: &gpui::Entity<WorkspaceConfigStore>, update: WorkspaceConfigUpdate, cx: &mut TestAppContext) {
    cx.update(|cx| store.update(cx, |s, cx| s.apply(update, cx)));
}

/// The list and the detail of one workspace, as the host answers the first reads.
fn open_with(store: &gpui::Entity<WorkspaceConfigStore>, pending: bool, cx: &mut TestAppContext) {
    let list = vec![WorkspaceSummary {
        id: "w".into(),
        name: "W".into(),
        config_revision: 1,
        pending_policy_confirmation: pending,
        missing_roots: 0,
    }];
    apply(store, WorkspaceConfigUpdate::Listed { seq: 1, result: Ok(list) }, cx);
    apply(store, WorkspaceConfigUpdate::Detail { seq: 1, workspace_id: "w".into(), result: Ok(detail("h1", pending)) }, cx);
}

/// Empties what the first reads sent, so a test sees only what the user's action sent.
fn drain(sent: &mut Sent) {
    while sent.try_recv().is_ok() {}
}

#[gpui::test]
fn a_save_that_cannot_leave_the_app_fails_and_reports_nothing_settled_but_the_failure(cx: &mut TestAppContext) {
    let (store, _, _) = watch(false, cx);
    open_with(&store, false, cx);
    assert!(!cx.update(|cx| store.update(cx, |s, cx| s.save("a = 1".into(), cx))));
    cx.update(|cx| {
        let state = store.read(cx).state();
        assert!(state.busy.is_none() && state.failure.is_some());
    });
}

#[gpui::test]
fn a_saved_text_is_reported_and_a_second_save_waits_for_the_first(cx: &mut TestAppContext) {
    let (store, events, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    open_with(&store, false, cx);
    drain(&mut sent);
    assert!(cx.update(|cx| store.update(cx, |s, cx| s.save("a = 1".into(), cx))));
    // The save names the hash of the detail it was made on.
    assert!(matches!(
        sent.try_recv(),
        Ok(Command::WorkspaceConfig(WorkspaceConfigCommand::Save { workspace_id, expected_hash, .. })) if workspace_id == "w" && expected_hash == "h1"
    ));
    assert!(!cx.update(|cx| store.update(cx, |s, cx| s.save("a = 2".into(), cx))));
    apply(&store, WorkspaceConfigUpdate::Saved { workspace_id: "w".into(), result: Ok(SaveOutcome::Saved(detail("h2", false))) }, cx);
    assert_eq!(events.borrow().as_slice(), [WorkspaceConfigEvent::Settled { op: Op::Save, ok: true }]);
    cx.update(|cx| assert_eq!(store.read(cx).state().detail.as_ref().map(|d| d.config_hash.clone()), Some("h2".into())));
}

#[gpui::test]
fn a_pending_change_is_answered_once_and_only_while_there_is_one(cx: &mut TestAppContext) {
    let (store, events, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    open_with(&store, true, cx);
    drain(&mut sent);
    assert!(!cx.update(|cx| store.update(cx, |s, cx| s.save("a = 1".into(), cx))), "a save would route around the confirmation");
    assert!(sent.try_recv().is_err());
    assert!(cx.update(|cx| store.update(cx, |s, cx| s.confirm(cx))));
    // The answer names the change as it was read: its workspace and its hash.
    assert!(matches!(
        sent.try_recv(),
        Ok(Command::WorkspaceConfig(WorkspaceConfigCommand::Decide { workspace_id, pending, decision: Decision::Confirm }))
            if workspace_id == "w" && pending.hash() == "h1"
    ));
    assert!(!cx.update(|cx| store.update(cx, |s, cx| s.reject(cx))), "one answer at a time");
    apply(
        &store,
        WorkspaceConfigUpdate::Decided { workspace_id: "w".into(), decision: Decision::Confirm, result: Ok(detail("h2", false)) },
        cx,
    );
    assert_eq!(events.borrow().as_slice(), [WorkspaceConfigEvent::Settled { op: Op::Confirm, ok: true }]);
    assert!(!cx.update(|cx| store.update(cx, |s, cx| s.confirm(cx))), "nothing is pending any more");
}

#[gpui::test]
fn a_stale_decision_is_reported_as_a_refusal(cx: &mut TestAppContext) {
    let (store, events, _sent) = watch(true, cx);
    open_with(&store, true, cx);
    cx.update(|cx| store.update(cx, |s, cx| s.reject(cx)));
    let stale = Err(RpcFailure { code: "workspace.config_changed".into() });
    apply(&store, WorkspaceConfigUpdate::Decided { workspace_id: "w".into(), decision: Decision::Reject, result: stale }, cx);
    assert_eq!(events.borrow().as_slice(), [WorkspaceConfigEvent::Settled { op: Op::Reject, ok: false }]);
    cx.update(|cx| assert!(store.read(cx).state().failure.as_ref().is_some_and(|f| f.stale)));
}

#[gpui::test]
fn an_answer_nobody_waits_for_settles_nothing(cx: &mut TestAppContext) {
    let (store, events, _sent) = watch(true, cx);
    open_with(&store, false, cx);
    apply(&store, WorkspaceConfigUpdate::Saved { workspace_id: "w".into(), result: Ok(SaveOutcome::Saved(detail("h9", false))) }, cx);
    assert!(events.borrow().is_empty());
    cx.update(|cx| assert_eq!(store.read(cx).state().detail.as_ref().map(|d| d.config_hash.clone()), Some("h1".into())));
}
