//! The edges of the sidebar and the slot (FUG-529): what changes under an open dialog, a hidden row or a busy form.

use std::time::Duration;

use fugue_module_database::TreeTarget;
use fugue_store::{
    DatabaseState, DbConnection, DbIdent, DbNodeContent, DbNodeKey, DbObject, DbObjectKind, DbOp, DbSaveMode, DbSchema, DbStatus,
};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::sidebar_tests::*;
use super::tests::{show, workspace};
use super::*;

const NEVER_PASSWORD: &str = "db-fix-failed:c:2:c1";

pub(super) fn change(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, change: impl FnOnce(&mut DatabaseState)) {
    store(frame, cx).update(cx, |store, cx| store.fake(change, cx));
    cx.run_until_parked();
}

pub(super) fn sent(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<DbOp> {
    store(frame, cx).read_with(cx, |store, _| store.state().busy().map(|write| write.op()))
}

fn never(host: &str) -> Vec<DbConnection> {
    let first = DbConnection { save_mode: DbSaveMode::Never, host: host.into(), ..conn("c1", "alpha") };
    vec![first, conn("c2", "beta")]
}

fn connection(id: &str) -> DbNodeKey {
    DbNodeKey::Connection { id: id.into() }
}

fn database() -> DbNodeKey {
    DbNodeKey::Database { id: "c1".into(), database: "app".into() }
}

fn public() -> DbNodeKey {
    DbNodeKey::Schema { id: "c1".into(), database: "app".into(), schema: "public".into() }
}

fn databases() -> DbNodeContent {
    DbNodeContent::Databases(vec![DbIdent::of("app".into())])
}

fn schemas() -> DbNodeContent {
    let public = DbSchema { name: DbIdent::of("public".into()), comment: String::new(), accessible: true };
    DbNodeContent::Schemas { database_name: DbIdent::of("app".into()), schemas: vec![public], warnings: vec![] }
}

fn tables() -> DbNodeContent {
    let users = DbObject { name: DbIdent::of("users".into()), kind: DbObjectKind::Table };
    DbNodeContent::Objects { objects: vec![users], warnings: vec![] }
}

/// The dialog that asks for the password of `alpha`, with something typed.
pub(super) fn asking(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    lists(frame, HOSTD, never("db.example.internal"), cx);
    // Pressed again with the connections already there, the item would hide them.
    if sidebar(frame, cx).0 != Section::Database {
        press(cx, "rail-database");
    }
    click(cx, ALPHA);
    change(frame, cx, |state| state.fake_node(HOSTD, &connection("c1"), Err("database.password_required")));
    click(cx, NEVER_PASSWORD);
    assert!(asked(cx));
}

#[gpui::test]
fn a_password_does_not_go_to_a_server_the_dialog_did_not_name(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    asking(&frame, cx);
    cx.simulate_input("made-up");
    // Saved elsewhere with another host while the dialog is open.
    lists(&frame, HOSTD, never("other.example.internal"), cx);
    click(cx, "dialog-action");
    assert_eq!(sent(&frame, cx), None);
    assert!(asked(cx), "the dialog stays to say why");
    // The field was emptied: with the server as it was, there is nothing to send.
    lists(&frame, HOSTD, never("db.example.internal"), cx);
    click(cx, "dialog-action");
    assert_eq!(sent(&frame, cx), None);
}

#[gpui::test]
fn a_password_too_long_for_the_host_is_said_and_stays_in_its_field(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    asking(&frame, cx);
    // Pasted: typing it a key at a time draws a frame for each.
    cx.update(|_, cx| ui_kit::copy_text("a".repeat(4097), cx));
    cx.simulate_keystrokes("ctrl-v");
    click(cx, "dialog-action");
    assert_eq!(sent(&frame, cx), None);
    assert!(asked(cx));
    // One character less is what the host takes, so the text was kept.
    cx.simulate_keystrokes("backspace");
    click(cx, "dialog-action");
    assert_eq!(sent(&frame, cx), Some(DbOp::Password));
}

/// Whichever layer says no. The store refuses a write while the vault is locked and keeps only names, so this
/// passes without the dialog's own comparison; that one is proven by
/// `a_password_does_not_go_to_a_server_the_dialog_did_not_name`.
#[gpui::test]
fn a_vault_that_locks_under_the_password_dialog_lets_nothing_be_sent(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    asking(&frame, cx);
    cx.simulate_input("made-up");
    change(&frame, cx, DatabaseState::fake_lock);
    click(cx, "dialog-action");
    assert_eq!(sent(&frame, cx), None);
}

#[gpui::test]
fn a_write_of_the_tree_that_is_refused_is_said_over_it(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, DELETE);
    click(cx, "dialog-action");
    assert!(cx.debug_bounds("database-tree-notice").is_none());
    let database = store(&frame, cx);
    assert!(database.update(cx, |store, cx| store.fake_written(Err("database.not_found"), cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("database-tree-notice").is_some());
    // The same for a password.
    asking(&frame, cx);
    assert!(cx.debug_bounds("database-tree-notice").is_none(), "the next action takes it away");
    cx.simulate_input("made-up");
    click(cx, "dialog-action");
    assert!(database.update(cx, |store, cx| store.fake_written(Err("database.auth_failed"), cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("database-tree-notice").is_some());
}

fn type_filter(frame: &Entity<AppFrame>, words: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let filter = frame.read(cx).database_tree.read(cx).filter().clone();
        filter.update(cx, |filter, cx| filter.focus(window, cx));
    });
    cx.simulate_input(words);
    cx.run_until_parked();
}

#[gpui::test]
fn a_filter_with_no_match_leaves_the_failed_list_and_its_retry_in_view(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    change(&frame, cx, |state| state.fake_list_failed(HOSTD, "unavailable"));
    type_filter(&frame, "zzz", cx);
    assert!(cx.debug_bounds("db-row-list:nomatch").is_some());
    assert!(cx.debug_bounds("db-fix-list:failed").is_some());
    assert!(cx.debug_bounds(ALPHA).is_none());
}

fn highlighted(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<String> {
    frame.read_with(cx, |frame, cx| frame.database_tree.read(cx).highlighted(cx).map(|key| key.to_string()))
}

fn reveal(frame: &Entity<AppFrame>, target: TreeTarget, cx: &mut VisualTestContext) {
    cx.update(|window, cx| frame.update(cx, |frame, cx| frame.database_tree.update(cx, |tree, cx| tree.reveal(target, window, cx))));
    cx.run_until_parked();
}

#[gpui::test]
fn a_place_deep_in_the_tree_is_shown_when_it_has_arrived(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    let users = TreeTarget::Object {
        id: "c1".into(),
        database: "app".into(),
        schema: "public".into(),
        kind: DbObjectKind::Table,
        name: "users".into(),
    };
    // Nothing is read yet: the parents are opened, and the selection waits for each read.
    reveal(&frame, users, cx);
    assert_eq!(selected(&frame, cx), None);
    assert_eq!(node(&frame, "c1", cx), DbStatus::Loading);
    change(&frame, cx, |state| {
        state.fake_node(HOSTD, &connection("c1"), Ok(databases()));
        state.fake_node(HOSTD, &database(), Ok(schemas()));
    });
    assert_eq!(selected(&frame, cx), None);
    change(&frame, cx, |state| state.fake_node(HOSTD, &public(), Ok(tables())));
    assert_eq!(selected(&frame, cx).as_deref(), Some("c1"));
    assert_eq!(highlighted(&frame, cx).as_deref(), Some("o:2:c1:3:app:6:public:5:table:5:users"));
    assert!(cx.debug_bounds("db-row-o:2:c1:3:app:6:public:5:table:5:users").is_some());
    // A node on the way, with its parents folded again.
    click(cx, ALPHA);
    assert!(cx.debug_bounds("db-row-s:2:c1:3:app:6:public").is_none());
    reveal(&frame, TreeTarget::Node(public()), cx);
    assert_eq!(highlighted(&frame, cx).as_deref(), Some("s:2:c1:3:app:6:public"));
    assert!(cx.debug_bounds("db-row-s:2:c1:3:app:6:public").is_some());
}

fn status(frame: &Entity<AppFrame>, key: &DbNodeKey, cx: &mut VisualTestContext) -> DbStatus {
    store(frame, cx).read_with(cx, |store, _| store.state().node_status(HOSTD, key).clone())
}

/// Open nodes as a lost host leaves them.
fn lose(frame: &Entity<AppFrame>, keys: Vec<DbNodeKey>, cx: &mut VisualTestContext) {
    change(frame, cx, move |state| {
        for key in keys {
            state.fake_node(HOSTD, &key, Err("unavailable"));
        }
    });
}

#[gpui::test]
fn what_was_open_and_lost_with_the_host_is_asked_again_also_out_of_view(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    click(cx, ALPHA);
    change(&frame, cx, |state| {
        state.fake_node(HOSTD, &connection("c1"), Ok(databases()));
        state.fake_open(HOSTD, &database());
    });
    // Hidden by the filter.
    type_filter(&frame, "gamma", cx);
    lose(&frame, vec![database()], cx);
    change(&frame, cx, DatabaseState::fake_reconnect);
    assert_eq!(status(&frame, &database(), cx), DbStatus::Loading);
    // The tree out of view: it is asked when the tree comes back.
    press(cx, "rail-sessions");
    lose(&frame, vec![database()], cx);
    change(&frame, cx, DatabaseState::fake_reconnect);
    assert!(matches!(status(&frame, &database(), cx), DbStatus::Failed(_)));
    press(cx, "rail-database");
    assert_eq!(status(&frame, &database(), cx), DbStatus::Loading);
    // Under a connection that was folded, nothing is read.
    store(&frame, cx).update(cx, |store, cx| store.close(HOSTD, &connection("c1"), cx));
    lose(&frame, vec![database()], cx);
    change(&frame, cx, DatabaseState::fake_reconnect);
    assert!(matches!(status(&frame, &database(), cx), DbStatus::Failed(_)));
}

#[gpui::test]
fn a_press_while_a_save_is_on_its_way_says_why_nothing_happens(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, EDIT);
    type_name(cx);
    click(cx, "database-save");
    assert_eq!(sent(&frame, cx), Some(DbOp::Save));
    for press_it in [EDIT, DUPLICATE] {
        pick(cx, GAMMA, press_it);
        assert!(!asked(cx));
        assert_eq!(open(&frame, cx), of(HOSTD, "c2"));
        assert!(cx.debug_bounds("database-form-failure").is_some());
    }
    answer(&frame, Some(conn("c2", "betax")), cx);
    assert!(cx.debug_bounds("database-form-failure").is_none(), "no longer true");
    pick(cx, GAMMA, EDIT);
    assert_eq!(open(&frame, cx), of(HOSTD, "c3"));
}

#[gpui::test]
fn a_connection_deleted_elsewhere_is_not_opened_and_says_so(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, GAMMA, EDIT);
    // The menu of `beta` is open when it is deleted elsewhere.
    pick(cx, BETA, "");
    change(&frame, cx, |state| state.fake_deleted(HOSTD, "c2"));
    cx.simulate_keystrokes(EDIT);
    cx.run_until_parked();
    assert_eq!(open(&frame, cx), of(HOSTD, "c3"), "the open form stays");
    assert!(cx.debug_bounds("database-form-failure").is_some());
    // The same with no form open: Escape leaves it.
    click(cx, "database-name");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(open(&frame, cx), None);
    lists(&frame, HOSTD, three(), cx);
    pick(cx, BETA, "");
    change(&frame, cx, |state| state.fake_deleted(HOSTD, "c2"));
    cx.simulate_keystrokes(DUPLICATE);
    cx.run_until_parked();
    assert!(cx.debug_bounds("database-not-done").is_some());
    assert_eq!(sent(&frame, cx), None);
}

#[gpui::test]
fn a_delete_from_the_tree_leaves_the_changes_in_its_form(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, EDIT);
    type_name(cx);
    pick(cx, BETA, DELETE);
    click(cx, "dialog-action");
    answer(&frame, None, cx);
    assert!(cx.debug_bounds(BETA).is_none());
    assert!(!asked(cx));
    assert_eq!(open(&frame, cx), of(HOSTD, "c2"), "the form stays with what was typed");
    assert!(cx.debug_bounds("database-name").is_some());
    assert_eq!(selected(&frame, cx).as_deref(), Some("c3"));
}

#[gpui::test]
fn a_copy_that_answers_for_another_workspace_opens_no_form(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, ALPHA, DUPLICATE);
    assert_eq!(sent(&frame, cx), Some(DbOp::Duplicate));
    press(cx, "rail-sessions");
    show(&frame, "sess-gemini-tokens", cx);
    press(cx, "rail-database");
    assert_eq!(workspace(&frame, cx), DESKTOP);
    answer(&frame, Some(conn("c9", "alpha copy")), cx);
    assert_eq!(open(&frame, cx), None);
}

#[gpui::test]
fn a_second_change_of_section_goes_on_from_what_is_on_screen(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    let length =
        |cx: &mut VisualTestContext| frame.read_with(cx, |frame, _| frame.section_swap.as_ref().map(|(swap, _)| swap.length(false)));
    super::tests::press(cx, "rail-sessions");
    assert!(length(cx).is_some_and(|length| length > Duration::ZERO));
    // Back before anything moved: what was leaving is whole still, so there is nothing to wait for.
    super::tests::press(cx, "rail-database");
    assert_eq!(length(cx), Some(Duration::ZERO));
}

#[gpui::test]
fn what_opens_the_sidebar_or_the_slot_by_pointer_moves_as_the_rail_does(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    cx.update(|window, _| window.activate_window());
    press(cx, "rail-database");
    frame.update(cx, |frame, cx| frame.toggle_sidebar(cx));
    cx.run_until_parked();
    frame.update(cx, |frame, _| frame.slot_motion = None);
    click(cx, "database-show");
    assert!(frame.read_with(cx, |frame, _| frame.slot_motion.is_some()), "the sidebar slides in");
    // New, with the slot given to another module: it changes as it does from the rail.
    press(cx, "rail-inbox");
    press(cx, "rail-database");
    press(cx, "rail-inbox");
    super::tests::press(cx, "database-add");
    assert!(frame.read_with(cx, |frame, _| !frame.switches.is_empty()), "the module moves in");
}

/// The drawn mark lies in the row of `beta`, which has the cursor, and clear of that row's More button.
fn beside_more(frame: &Entity<AppFrame>, mark: &'static str, cx: &mut VisualTestContext) {
    assert_eq!(highlighted(frame, cx).as_deref(), Some("c:2:c2"));
    let row = cx.debug_bounds(BETA).unwrap();
    let more = cx.debug_bounds("db-more-c:2:c2").unwrap();
    let mark = cx.debug_bounds(mark).unwrap_or_else(|| panic!("{mark} is not drawn"));
    assert!(row.contains(&mark.center()));
    assert!(!mark.intersects(&more));
}

#[gpui::test]
fn the_row_with_the_cursor_keeps_its_marks_beside_more(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, EDIT);
    cx.update(|window, cx| {
        let list = frame.read(cx).database_tree.read(cx).focus_handle(cx);
        window.focus(&list, cx);
    });
    cx.simulate_keystrokes("home down");
    cx.run_until_parked();
    beside_more(&frame, "db-mark-form-open", cx);
    // Read again while what was read stays.
    change(&frame, cx, |state| {
        state.fake_node(HOSTD, &connection("c2"), Ok(databases()));
        state.fake_reading(HOSTD, &connection("c2"));
    });
    beside_more(&frame, "db-mark-busy", cx);
}
