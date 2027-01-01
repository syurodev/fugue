//! The connections in the sidebar and the slot beside them, driven on the real frame (FUG-529). The test is the
//! host: it lists the connections and answers what is written.

use fugue_store::{DatabaseStore, DbAuth, DbConnection, DbEngine, DbNodeKey, DbOp, DbSaveMode, DbScope, DbStatus, Split};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use gpui_component::WindowExt as _;

use super::tests::{demo, show, workspace};
use super::*;

pub(super) const HOSTD: &str = "ws-hostd";
pub(super) const DESKTOP: &str = "ws-desktop";

pub(super) const ALPHA: &str = "db-row-c:2:c1";
pub(super) const BETA: &str = "db-row-c:2:c2";
pub(super) const GAMMA: &str = "db-row-c:2:c3";

pub(super) fn conn(id: &str, name: &str) -> DbConnection {
    DbConnection {
        id: id.into(),
        name: name.into(),
        engine: DbEngine::Postgres,
        host: "db.example.internal".into(),
        port: 5432,
        user: "app".into(),
        auth: DbAuth::UserPassword,
        save_mode: DbSaveMode::Forever,
        scope: DbScope::Global,
        env_label: "dev".into(),
        ..DbConnection::default()
    }
}

pub(super) fn three() -> Vec<DbConnection> {
    vec![conn("c1", "alpha"), conn("c2", "beta"), conn("c3", "gamma")]
}

pub(super) fn store(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Entity<DatabaseStore> {
    frame.read_with(cx, |frame, cx| frame.store.read(cx).database().clone())
}

pub(super) fn lists(frame: &Entity<AppFrame>, workspace: &str, connections: Vec<DbConnection>, cx: &mut VisualTestContext) {
    let database = store(frame, cx);
    database.update(cx, |store, cx| store.fake(|state| state.fake_list(workspace, connections), cx));
    cx.run_until_parked();
}

/// The frame with the test as its host, and three connections in one workspace and one in the other.
pub(super) fn seeded(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    let (frame, cx) = demo(cx);
    let database = store(&frame, cx);
    database.update(cx, |store, _| store.fake_host());
    lists(&frame, HOSTD, three(), cx);
    lists(&frame, DESKTOP, vec![conn("d1", "delta")], cx);
    show(&frame, "sess-claude-host", cx);
    (frame, cx)
}

pub(super) fn answer(frame: &Entity<AppFrame>, record: Option<DbConnection>, cx: &mut VisualTestContext) {
    let database = store(frame, cx);
    assert!(database.update(cx, |store, cx| store.fake_written(Ok(record), cx)), "no write was sent");
    cx.run_until_parked();
}

pub(super) fn click(cx: &mut VisualTestContext, what: &'static str) {
    let at = cx.debug_bounds(what).unwrap_or_else(|| panic!("{what} is not drawn")).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

/// The row's menu by a right click, then the arrows to the entry and Enter.
pub(super) fn pick(cx: &mut VisualTestContext, row: &'static str, keys: &str) {
    let at = cx.debug_bounds(row).unwrap_or_else(|| panic!("{row} is not drawn")).center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

/// A press on a rail item, and the frame once what it moved has arrived.
pub(super) fn press(cx: &mut VisualTestContext, rail: &'static str) {
    super::tests::press(cx, rail);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

pub(super) const EDIT: &str = "down down enter";
pub(super) const DUPLICATE: &str = "down down down enter";
pub(super) const DELETE: &str = "end enter";

/// Types into the name field, so that the form has something to lose.
pub(super) fn type_name(cx: &mut VisualTestContext) {
    let field = cx.debug_bounds("database-name").unwrap_or_else(|| panic!("the form is not drawn"));
    let at = gpui::point(field.left() + ui_kit::screen_px(20.0), field.bottom() - ui_kit::screen_px(10.0));
    cx.simulate_click(at, Modifiers::none());
    cx.simulate_input("x");
    cx.run_until_parked();
}

pub(super) fn sidebar(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> (Section, bool) {
    frame.read_with(cx, |frame, _| (frame.section, frame.sidebar_open))
}

pub(super) fn open(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<(String, String)> {
    frame.read_with(cx, |frame, cx| frame.database.read(cx).open_connection(cx))
}

pub(super) fn selected(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<String> {
    frame.read_with(cx, |frame, cx| frame.database_tree.read(cx).selected_connection().map(str::to_owned))
}

pub(super) fn listed(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> String {
    frame.read_with(cx, |frame, cx| frame.database_tree.read(cx).workspace_id().to_owned())
}

pub(super) fn asked(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| window.has_active_dialog(cx))
}

pub(super) fn of(workspace: &str, id: &str) -> Option<(String, String)> {
    Some((workspace.to_owned(), id.to_owned()))
}

/// A second slot beside the active one, which takes the module; the first one stays active.
pub(super) fn beside(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, kind: SlotKind) {
    frame.update(cx, |frame, cx| {
        let first = frame.grid.active();
        let other = frame.grid.split(first, Split::Right).unwrap();
        frame.grid.open_kind(other, kind);
        assert!(frame.grid.focus(first));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_rail_items_switch_the_sidebar_and_a_second_press_hides_it(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    assert_eq!(sidebar(&frame, cx), (Section::Database, true));
    assert!(cx.debug_bounds(ALPHA).is_some(), "the connections are in the sidebar");
    press(cx, "rail-database");
    assert_eq!(sidebar(&frame, cx), (Section::Database, false));
    press(cx, "rail-database");
    assert_eq!(sidebar(&frame, cx), (Section::Database, true));
    press(cx, "rail-sessions");
    assert_eq!(sidebar(&frame, cx), (Section::Sessions, true));
    assert!(cx.debug_bounds(ALPHA).is_none());
    // Its slot is not the active one: the press brings it forward and hides nothing.
    press(cx, "rail-database");
    beside(&frame, cx, SlotKind::Inbox);
    frame.update(cx, |frame, cx| {
        let inbox = frame.grid.slots().iter().find(|slot| slot.kind == SlotKind::Inbox).unwrap().id;
        assert!(frame.grid.focus(inbox));
        frame.grid_changed(cx);
    });
    press(cx, "rail-database");
    assert_eq!(sidebar(&frame, cx), (Section::Database, true));
    assert!(frame.read_with(cx, |frame, _| frame.grid.active_kind() == SlotKind::Database));
}

#[gpui::test]
fn the_start_page_asks_for_the_connections_only_when_the_sidebar_does_not_show_them(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    assert!(cx.debug_bounds("database-new").is_some());
    assert!(cx.debug_bounds("database-show").is_none());
    // Hidden.
    frame.update(cx, |frame, cx| frame.toggle_sidebar(cx));
    cx.run_until_parked();
    click(cx, "database-show");
    assert_eq!(sidebar(&frame, cx), (Section::Database, true));
    assert!(cx.debug_bounds("database-show").is_none());
    // Showing another section, with the Database slot beside a session.
    beside(&frame, cx, SlotKind::Session);
    press(cx, "rail-sessions");
    click(cx, "database-show");
    assert_eq!(sidebar(&frame, cx), (Section::Database, true));
    click(cx, "database-new");
    assert!(cx.debug_bounds("database-name").is_some(), "the form of a new connection");
    assert_eq!(open(&frame, cx), None);
}

#[gpui::test]
fn edit_from_the_sidebar_brings_the_slot_with_the_form_and_marks_the_row(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    // Another module takes the slot; the sidebar keeps the connections.
    press(cx, "rail-inbox");
    assert!(cx.debug_bounds("db-mark-form-open").is_none());
    pick(cx, BETA, EDIT);
    assert_eq!(open(&frame, cx), of(HOSTD, "c2"));
    let (row, mark) = (cx.debug_bounds(BETA).unwrap(), cx.debug_bounds("db-mark-form-open").unwrap());
    assert!(row.contains(&mark.center()), "the mark is on the row of the form");
    // Closed again, the mark goes.
    press(cx, "rail-inbox");
    assert!(cx.debug_bounds("db-mark-form-open").is_none());
    click(cx, "database-add");
    assert!(cx.debug_bounds("database-name").is_some());
}

#[gpui::test]
fn a_press_in_the_sidebar_never_throws_a_draft_away_unasked(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    pick(cx, BETA, EDIT);
    // Nothing changed: the next one takes its place.
    pick(cx, GAMMA, EDIT);
    assert!(!asked(cx));
    assert_eq!(open(&frame, cx), of(HOSTD, "c3"));
    type_name(cx);
    pick(cx, BETA, EDIT);
    assert!(asked(cx), "the draft is asked about");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(open(&frame, cx), of(HOSTD, "c3"));
    // Also with the slot given to another module meanwhile.
    press(cx, "rail-inbox");
    click(cx, "database-add");
    assert!(asked(cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(open(&frame, cx), of(HOSTD, "c3"));
    pick(cx, ALPHA, DUPLICATE);
    assert!(asked(cx), "a copy asks before it is made");
    let database = store(&frame, cx);
    assert!(database.read_with(cx, |store, _| store.state().busy().is_none()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    pick(cx, BETA, EDIT);
    click(cx, "dialog-action");
    assert_eq!(open(&frame, cx), of(HOSTD, "c2"));
}

#[gpui::test]
fn a_save_selects_its_connection_and_a_copy_is_scrolled_to(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    let mut many = three();
    many.extend((10..200).map(|n| conn(&format!("m{n}"), &format!("m-{n}"))));
    lists(&frame, HOSTD, many.clone(), cx);
    press(cx, "rail-database");
    pick(cx, ALPHA, EDIT);
    click(cx, ALPHA);
    assert_eq!(selected(&frame, cx).as_deref(), Some("c1"));
    // The form of another one is saved, with the selection elsewhere.
    pick(cx, BETA, EDIT);
    click(cx, ALPHA);
    type_name(cx);
    click(cx, "database-save");
    assert_eq!(selected(&frame, cx).as_deref(), Some("c1"), "nothing moves before the host answers");
    answer(&frame, Some(conn("c2", "betax")), cx);
    assert_eq!(selected(&frame, cx).as_deref(), Some("c2"));
    // A copy that sorts far below what is drawn.
    assert!(cx.debug_bounds("db-row-c:2:c9").is_none());
    pick(cx, ALPHA, DUPLICATE);
    answer(&frame, Some(conn("c9", "zulu")), cx);
    assert_eq!(open(&frame, cx), of(HOSTD, "c9"));
    // Its row comes with the list that is read again; until then the selection waits.
    assert_eq!(selected(&frame, cx).as_deref(), Some("c1"));
    many.push(conn("c9", "zulu"));
    lists(&frame, HOSTD, many, cx);
    assert_eq!(selected(&frame, cx).as_deref(), Some("c9"));
    assert!(cx.debug_bounds("db-row-c:2:c9").is_some(), "its row is scrolled into view");
}

#[gpui::test]
fn after_a_delete_the_selection_goes_to_the_neighbour(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    click(cx, BETA);
    pick(cx, BETA, DELETE);
    assert!(asked(cx));
    click(cx, "dialog-action");
    answer(&frame, None, cx);
    assert!(cx.debug_bounds(BETA).is_none());
    assert_eq!(selected(&frame, cx).as_deref(), Some("c3"), "the one after it");
    pick(cx, GAMMA, DELETE);
    click(cx, "dialog-action");
    answer(&frame, None, cx);
    assert_eq!(selected(&frame, cx).as_deref(), Some("c1"), "the one before, at the end");
}

#[gpui::test]
fn the_sidebar_and_the_slot_are_for_one_workspace(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    assert_eq!((listed(&frame, cx), workspace(&frame, cx)), (HOSTD.into(), HOSTD.into()));
    // From a session of another workspace, with one slot.
    press(cx, "rail-sessions");
    show(&frame, "sess-gemini-tokens", cx);
    press(cx, "rail-database");
    assert_eq!((listed(&frame, cx), workspace(&frame, cx)), (DESKTOP.into(), DESKTOP.into()));
    assert!(cx.debug_bounds("db-row-c:2:d1").is_some() && cx.debug_bounds(ALPHA).is_none());
    // The same with the sidebar hidden.
    press(cx, "rail-sessions");
    show(&frame, "sess-claude-host", cx);
    frame.update(cx, |frame, cx| frame.toggle_sidebar(cx));
    cx.run_until_parked();
    press(cx, "rail-database");
    assert_eq!((listed(&frame, cx), workspace(&frame, cx)), (HOSTD.into(), HOSTD.into()));
    assert!(cx.debug_bounds(ALPHA).is_some());
}

#[gpui::test]
fn a_new_connection_from_the_sidebar_stays_in_the_workspace_it_shows(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    // Another slot with a session of another workspace takes the keyboard; the sidebar stays.
    beside(&frame, cx, SlotKind::Session);
    frame.update(cx, |frame, cx| {
        let other = frame.grid.slots().iter().find(|slot| slot.kind == SlotKind::Session).unwrap().id;
        assert!(frame.grid.focus(other));
        assert!(frame.grid.set_session(other, "sess-gemini-tokens"));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert_eq!(listed(&frame, cx), HOSTD);
    pick(cx, BETA, EDIT);
    assert_eq!(open(&frame, cx), of(HOSTD, "c2"));
    assert_eq!((listed(&frame, cx), workspace(&frame, cx)), (HOSTD.into(), HOSTD.into()));
    // The rail item, from that session, changes both.
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.slots().iter().find(|slot| slot.kind == SlotKind::Session).unwrap().id;
        assert!(frame.grid.focus(slot));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    press(cx, "rail-database");
    assert_eq!((listed(&frame, cx), workspace(&frame, cx)), (DESKTOP.into(), DESKTOP.into()));
}

pub(super) fn node(frame: &Entity<AppFrame>, id: &str, cx: &mut VisualTestContext) -> DbStatus {
    let database = store(frame, cx);
    database.read_with(cx, |store, _| store.state().node_status(HOSTD, &DbNodeKey::Connection { id: id.into() }).clone())
}

#[gpui::test]
fn nothing_under_a_connection_is_read_before_it_is_unfolded(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    assert_eq!(node(&frame, "c1", cx), DbStatus::NotRead);
    click(cx, ALPHA);
    assert_eq!(node(&frame, "c1", cx), DbStatus::Loading);
    assert_eq!(node(&frame, "c2", cx), DbStatus::NotRead);
    assert!(cx.debug_bounds("db-row-wait:c:2:c1").is_some(), "its row says it is loading");
    // Pressed again it folds, and keeps what it asked.
    click(cx, ALPHA);
    assert!(cx.debug_bounds("db-row-wait:c:2:c1").is_none());
}

#[gpui::test]
fn the_menu_of_a_connection_is_reached_without_a_right_click(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    press(cx, "rail-database");
    // A press puts the keyboard in the list; Shift+F10 opens the menu of the row under the cursor.
    click(cx, BETA);
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    // Opened from the keyboard, the first entry is marked already.
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(open(&frame, cx), of(HOSTD, "c2"));
    click(cx, "db-more-c:2:c3");
    cx.simulate_keystrokes(EDIT);
    cx.run_until_parked();
    assert_eq!(open(&frame, cx), of(HOSTD, "c3"));
}

#[gpui::test]
fn a_connection_that_saves_no_password_asks_for_it_and_hands_it_to_the_store(cx: &mut TestAppContext) {
    let (frame, cx) = seeded(cx);
    let never = DbConnection { save_mode: DbSaveMode::Never, ..conn("c1", "alpha") };
    lists(&frame, HOSTD, vec![never, conn("c2", "beta")], cx);
    press(cx, "rail-database");
    click(cx, ALPHA);
    // The selection is elsewhere when the failure comes.
    click(cx, BETA);
    let database = store(&frame, cx);
    let key = DbNodeKey::Connection { id: "c1".into() };
    database.update(cx, |store, cx| store.fake(|state| state.fake_node(HOSTD, &key, Err("database.password_required")), cx));
    cx.run_until_parked();
    click(cx, "db-fix-failed:c:2:c1");
    assert!(asked(cx));
    // The failed row will go: the keyboard is left on the node it belongs to, not on what follows it.
    assert_eq!(selected(&frame, cx).as_deref(), Some("c1"));
    cx.simulate_input("made-up");
    cx.run_until_parked();
    click(cx, "dialog-action");
    assert!(!asked(cx));
    let sent = database.read_with(cx, |store, _| store.state().busy().map(|write| write.op()));
    assert_eq!(sent, Some(DbOp::Password));
}
