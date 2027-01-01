//! What is asked now and answered later (FUG-529): behind the discard question, by a send that fails in the call
//! that made it, or after the sidebar and the slot have moved to another workspace.

use fugue_store::DbOp;
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::review_tests::{asking, change, sent};
use super::sidebar_tests::*;
use super::tests::{show, workspace};
use super::*;

/// The slot moved to the other workspace while a dialog is open.
fn move_away(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        frame.grid.set_database_workspace(DESKTOP);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert_eq!(workspace(frame, cx), DESKTOP);
}

/// The host no longer lists any workspace.
fn remove_all(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.report_workspaces(Vec::new(), cx)));
    cx.run_until_parked();
    assert_eq!(workspace(frame, cx), "");
}

/// The form of `beta` with a change in it.
fn dirty(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, EDIT);
    type_name(cx);
    (frame, cx)
}

/// After "Discard Changes": the form of `beta` is still there with its change, and says why.
fn kept(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    click(cx, "dialog-action");
    assert!(!asked(cx));
    assert_eq!(open(frame, cx), of(HOSTD, "c2"));
    assert!(cx.debug_bounds("database-form-failure").is_some());
    assert_eq!(sent(frame, cx), None);
    // Still changed: leaving it asks again.
    cx.simulate_keystrokes("escape");
    click(cx, "database-name");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(asked(cx));
}

#[gpui::test]
fn a_new_asked_before_the_last_workspace_went_keeps_the_draft(cx: &mut TestAppContext) {
    let (frame, cx) = dirty(cx);
    click(cx, "database-add");
    assert!(asked(cx));
    remove_all(&frame, cx);
    kept(&frame, cx);
}

#[gpui::test]
fn a_new_asked_before_the_slot_moved_keeps_the_draft(cx: &mut TestAppContext) {
    let (frame, cx) = dirty(cx);
    click(cx, "database-add");
    move_away(&frame, cx);
    kept(&frame, cx);
}

#[gpui::test]
fn an_edit_asked_before_the_slot_moved_keeps_the_draft(cx: &mut TestAppContext) {
    let (frame, cx) = dirty(cx);
    pick(cx, GAMMA, EDIT);
    assert!(asked(cx));
    move_away(&frame, cx);
    kept(&frame, cx);
}

#[gpui::test]
fn a_duplicate_asked_before_the_slot_moved_copies_nothing(cx: &mut TestAppContext) {
    let (frame, cx) = dirty(cx);
    pick(cx, GAMMA, DUPLICATE);
    assert!(asked(cx));
    move_away(&frame, cx);
    kept(&frame, cx);
}

#[gpui::test]
fn an_edit_of_a_connection_deleted_under_the_question_keeps_the_draft(cx: &mut TestAppContext) {
    let (frame, cx) = dirty(cx);
    pick(cx, GAMMA, EDIT);
    change(&frame, cx, |state| state.fake_deleted(HOSTD, "c3"));
    kept(&frame, cx);
}

fn unreachable(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    store(frame, cx).update(cx, |store, _| store.fake_unreachable());
}

#[gpui::test]
fn a_copy_that_could_not_be_sent_is_said_by_the_slot(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    unreachable(&frame, cx);
    pick(cx, ALPHA, DUPLICATE);
    assert_eq!(sent(&frame, cx), None, "the store has ended the write");
    assert!(cx.debug_bounds("database-not-done").is_some());
}

#[gpui::test]
fn a_delete_or_a_password_that_could_not_be_sent_is_said_over_the_tree(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, DELETE);
    unreachable(&frame, cx);
    click(cx, "dialog-action");
    assert!(cx.debug_bounds("database-tree-notice").is_some());
    store(&frame, cx).update(cx, |store, _| store.fake_host());
    asking(&frame, cx);
    assert!(cx.debug_bounds("database-tree-notice").is_none());
    cx.simulate_input("made-up");
    unreachable(&frame, cx);
    click(cx, "dialog-action");
    assert!(cx.debug_bounds("database-tree-notice").is_some());
}

#[gpui::test]
fn a_save_that_could_not_be_sent_is_said_by_the_form(cx: &mut TestAppContext) {
    let (frame, cx) = dirty(cx);
    unreachable(&frame, cx);
    click(cx, "database-save");
    assert_eq!(sent(&frame, cx), None);
    assert!(cx.debug_bounds("database-form-failure").is_some());
    // The form is not held for an answer that will not come.
    store(&frame, cx).update(cx, |store, _| store.fake_host());
    click(cx, "database-save");
    assert_eq!(sent(&frame, cx), Some(DbOp::Save));
}

#[gpui::test]
fn a_write_of_the_tree_that_fails_after_a_move_is_said_in_its_own_workspace(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, DELETE);
    click(cx, "dialog-action");
    press(cx, "rail-sessions");
    show(&frame, "sess-gemini-tokens", cx);
    press(cx, "rail-database");
    assert_eq!(listed(&frame, cx), DESKTOP);
    let database = store(&frame, cx);
    assert!(database.update(cx, |store, cx| store.fake_written(Err("database.not_found"), cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("database-tree-notice").is_none(), "not over another workspace");
    move_to(&frame, HOSTD, cx);
    assert!(cx.debug_bounds("database-tree-notice").is_some());
    move_to(&frame, DESKTOP, cx);
    assert!(cx.debug_bounds("database-tree-notice").is_none());
}

fn move_to(frame: &Entity<AppFrame>, workspace: &str, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        frame.grid.set_database_workspace(workspace);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert_eq!(listed(frame, cx), workspace);
}
