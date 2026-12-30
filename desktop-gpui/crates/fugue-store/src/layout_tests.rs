//! The layout store on the GPUI test context: what it sends and when, with the debounce on the test clock.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use fugue_hostlink::{Command, LayoutCommand, LayoutUpdate, RpcFailure, SavedLayout, LAYOUT_CONFLICT};
use gpui::{AppContext as _, Entity, TestAppContext};
use tokio::sync::mpsc::UnboundedReceiver;

use super::{LayoutEvent, LayoutStore, DEBOUNCE, MAIN_WINDOW_ID, READ_RETRY, WRITE_RETRY};
use crate::grid_types::SessionOpening;
use crate::GridModel;

type Sent = UnboundedReceiver<Command>;

thread_local! {
    /// The owner token of the store the current test built, which its answers carry.
    static OWNER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn owner() -> u64 {
    OWNER.with(std::cell::Cell::get)
}

struct Rig {
    store: Entity<LayoutStore>,
    sent: Sent,
    events: Rc<RefCell<Vec<LayoutEvent>>>,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let (handle, sent) = fugue_hostlink::Handle::watched();
    let store = cx.new(|_| LayoutStore::new(MAIN_WINDOW_ID, Some(handle)));
    OWNER.with(|o| o.set(cx.update(|cx| store.read(cx).owner())));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&store, move |_, event: &LayoutEvent, _| seen.borrow_mut().push(*event)).detach());
    Rig { store, sent, events }
}

fn next(sent: &mut Sent) -> Option<LayoutCommand> {
    match sent.try_recv() {
        Ok(Command::Layout(command)) => Some(command),
        Ok(_) => panic!("not a layout command"),
        Err(_) => None,
    }
}

fn loaded(generation: u64, revision: u64, document: &[u8]) -> LayoutUpdate {
    LayoutUpdate::Loaded {
        generation,
        window_id: MAIN_WINDOW_ID.into(),
        result: Ok(SavedLayout { revision, document: document.to_vec() }),
        owner: owner(),
    }
}

fn saved(result: Result<u64, &str>) -> LayoutUpdate {
    LayoutUpdate::Saved {
        window_id: MAIN_WINDOW_ID.into(),
        result: result.map_err(|code| RpcFailure { code: code.into() }),
        owner: owner(),
    }
}

fn apply(store: &Entity<LayoutStore>, update: LayoutUpdate, cx: &mut TestAppContext) {
    cx.update(|cx| store.update(cx, |s, cx| s.apply(update, cx)));
}

fn grid_with(session: &str) -> GridModel {
    let mut grid = GridModel::new();
    grid.place_session(session, SessionOpening::Plain);
    grid
}

fn changed(store: &Entity<LayoutStore>, grid: &GridModel, touch: bool, cx: &mut TestAppContext) {
    cx.update(|cx| {
        store.update(cx, |s, cx| {
            if touch {
                s.touch();
            }
            s.changed(grid, cx);
        })
    });
}

fn connect(rig: &mut Rig, cx: &mut TestAppContext) {
    cx.update(|cx| rig.store.update(cx, |s, cx| s.connected(cx)));
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Load { window_id, .. }) if window_id == MAIN_WINDOW_ID));
}

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(DEBOUNCE + Duration::from_millis(10));
    cx.run_until_parked();
}

#[gpui::test]
fn a_stored_layout_is_announced_and_restored_once(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    let stored = crate::layout_doc::encode(&grid_with("sess-a"), Some("host")).unwrap();
    apply(&rig.store, loaded(1, 3, &stored), cx);
    assert_eq!(*rig.events.borrow(), [LayoutEvent::RestoreReady]);
    let restored = cx.update(|cx| rig.store.update(cx, |s, _| s.take_restore())).unwrap();
    assert_eq!(restored.grid.shown_sessions(), vec!["sess-a".to_owned()]);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.restored(&restored.grid, true, cx)));
    assert_eq!(cx.read(|cx| rig.store.read(cx).settings_pane().map(str::to_owned)).as_deref(), Some("host"));
    assert!(cx.update(|cx| rig.store.update(cx, |s, _| s.take_restore())).is_none());
    // The restored grid is the host's: nothing is written for it.
    changed(&rig.store, &restored.grid, false, cx);
    settle(cx);
    assert!(next(&mut rig.sent).is_none());
}

#[gpui::test]
fn changes_are_coalesced_into_one_write_after_the_debounce(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 5, b""), cx);
    for name in ["a", "b", "c"] {
        changed(&rig.store, &grid_with(name), true, cx);
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert!(next(&mut rig.sent).is_none(), "still inside the debounce");
    settle(cx);
    let Some(LayoutCommand::Put { window_id, expected_revision, document, .. }) = next(&mut rig.sent) else { panic!("no write") };
    assert_eq!((window_id.as_str(), expected_revision), (MAIN_WINDOW_ID, 5));
    assert!(String::from_utf8_lossy(&document).contains("\"c\""));
    assert!(next(&mut rig.sent).is_none());
    // A change while the write is in flight waits; the answer sends it with the new revision.
    changed(&rig.store, &grid_with("d"), true, cx);
    settle(cx);
    assert!(next(&mut rig.sent).is_none());
    apply(&rig.store, saved(Ok(6)), cx);
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { expected_revision: 6, .. })));
}

#[gpui::test]
fn a_conflict_reads_again_and_retries_once_then_stops(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 2, b""), cx);
    changed(&rig.store, &grid_with("mine"), true, cx);
    settle(cx);
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { expected_revision: 2, .. })));
    apply(&rig.store, saved(Err(LAYOUT_CONFLICT)), cx);
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Load { .. })));
    apply(&rig.store, loaded(2, 8, br#"{"schema_version":1,"columns":[{"slots":[{"kind":"empty"}]}]}"#), cx);
    let Some(LayoutCommand::Put { expected_revision, document, .. }) = next(&mut rig.sent) else { panic!("no retry") };
    assert_eq!(expected_revision, 8);
    assert!(String::from_utf8_lossy(&document).contains("mine"));
    apply(&rig.store, saved(Err(LAYOUT_CONFLICT)), cx);
    assert!(next(&mut rig.sent).is_none(), "a second conflict gives up");
    cx.update(|cx| rig.store.update(cx, |s, cx| s.connected(cx)));
    assert!(next(&mut rig.sent).is_none());
}

#[gpui::test]
fn a_pane_choice_is_saved_with_the_layout_and_an_answer_for_another_window_is_ignored(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 1, b""), cx);
    changed(&rig.store, &GridModel::new(), true, cx);
    settle(cx);
    next(&mut rig.sent);
    apply(&rig.store, saved(Ok(2)), cx);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.set_settings_pane("workspaces", cx)));
    settle(cx);
    let Some(LayoutCommand::Put { document, .. }) = next(&mut rig.sent) else { panic!("no write") };
    assert!(String::from_utf8_lossy(&document).contains(r#""settings_pane":"workspaces""#));
    let other = LayoutUpdate::Saved { window_id: "other".into(), result: Err(RpcFailure { code: "x".into() }), owner: owner() };
    apply(&rig.store, other, cx);
    assert!(next(&mut rig.sent).is_none());
}

#[gpui::test]
fn a_sidebar_width_is_saved_with_the_layout(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 1, b""), cx);
    changed(&rig.store, &GridModel::new(), true, cx);
    settle(cx);
    next(&mut rig.sent);
    apply(&rig.store, saved(Ok(2)), cx);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.set_sidebar_width(340.0, cx)));
    settle(cx);
    let Some(LayoutCommand::Put { document, .. }) = next(&mut rig.sent) else { panic!("no write") };
    assert!(String::from_utf8_lossy(&document).contains(r#""sidebar_width":340"#));
}

#[gpui::test]
fn a_sidebar_width_chosen_before_the_restore_stays(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.set_sidebar_width(340.0, cx)));
    let stored = crate::layout_doc::encode_snapshot(&grid_with("sess-a").snapshot(), None, Some(220.0)).unwrap();
    apply(&rig.store, loaded(1, 3, &stored), cx);
    let restored = cx.update(|cx| rig.store.update(cx, |s, _| s.take_restore())).unwrap();
    assert_eq!(restored.sidebar_width, None, "the user's width is not replaced");
    cx.update(|cx| rig.store.update(cx, |s, cx| s.restored(&restored.grid, true, cx)));
    settle(cx);
    let Some(LayoutCommand::Put { document, .. }) = next(&mut rig.sent) else { panic!("no write") };
    assert!(String::from_utf8_lossy(&document).contains(r#""sidebar_width":340"#));
}

#[gpui::test]
fn without_a_link_nothing_is_sent_and_nothing_waits(cx: &mut TestAppContext) {
    let store = cx.new(|_| LayoutStore::new(MAIN_WINDOW_ID, None));
    cx.update(|cx| store.update(cx, |s, cx| s.connected(cx)));
    changed(&store, &grid_with("a"), true, cx);
    settle(cx);
    assert!(!cx.read(|cx| store.read(cx).restore_ready()));
}

#[gpui::test]
fn a_write_that_failed_because_the_link_was_down_is_sent_when_it_comes_back(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 2, b""), cx);
    changed(&rig.store, &grid_with("mine"), true, cx);
    settle(cx);
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { .. })));
    apply(&rig.store, saved(Err("unavailable")), cx);
    assert!(next(&mut rig.sent).is_none());
    cx.update(|cx| rig.store.update(cx, |s, cx| s.connected(cx)));
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { expected_revision: 2, .. })));
    // A refusal of the document itself is dropped.
    apply(&rig.store, saved(Err("appstate.invalid_document")), cx);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.connected(cx)));
    assert!(next(&mut rig.sent).is_none());
}

#[gpui::test]
fn a_waiting_write_goes_out_at_once_when_the_app_flushes(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 4, b""), cx);
    changed(&rig.store, &grid_with("last"), true, cx);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.flush(&grid_with("last"), cx)));
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { expected_revision: 4, .. })));
}

#[gpui::test]
fn a_flush_takes_in_what_changed_with_no_gesture(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 4, b""), cx);
    let mut grid = GridModel::new();
    grid.code_mut().open("w", crate::CodeTab { path: "a".into(), ..Default::default() });
    changed(&rig.store, &grid, true, cx);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.flush(&grid, cx)));
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { .. })));
    apply(&rig.store, saved(Ok(5)), cx);
    // Scrolled, and then quit: nobody has told the store.
    grid.code_mut().set_scroll(40);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.flush(&grid, cx)));
    let Some(LayoutCommand::Put { document, .. }) = next(&mut rig.sent) else { panic!("the scroll was not sent") };
    assert!(String::from_utf8_lossy(&document).contains("40"));
}

#[gpui::test]
fn a_first_read_that_failed_is_asked_once_more_after_the_delay(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    let failed = LayoutUpdate::Loaded {
        generation: 1,
        window_id: MAIN_WINDOW_ID.into(),
        result: Err(RpcFailure { code: "unavailable".into() }),
        owner: owner(),
    };
    apply(&rig.store, failed, cx);
    assert!(next(&mut rig.sent).is_none());
    cx.executor().advance_clock(READ_RETRY + Duration::from_millis(10));
    cx.run_until_parked();
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Load { generation: 2, .. })));
}

#[gpui::test]
fn a_pane_chosen_before_the_restore_stays_and_is_saved_with_the_restored_layout(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    cx.update(|cx| rig.store.update(cx, |s, cx| s.set_settings_pane("workspaces", cx)));
    let stored = crate::layout_doc::encode(&grid_with("sess-a"), Some("host")).unwrap();
    apply(&rig.store, loaded(1, 3, &stored), cx);
    let restored = cx.update(|cx| rig.store.update(cx, |s, _| s.take_restore())).unwrap();
    assert_eq!(restored.settings_pane, None, "the user's choice is not replaced");
    cx.update(|cx| rig.store.update(cx, |s, cx| s.restored(&restored.grid, true, cx)));
    settle(cx);
    let Some(LayoutCommand::Put { document, .. }) = next(&mut rig.sent) else { panic!("no write") };
    assert!(String::from_utf8_lossy(&document).contains(r#""settings_pane":"workspaces""#));
}

#[gpui::test]
fn a_restore_that_gave_nothing_saves_the_current_grid_over_the_unreadable_document(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 3, b"garbage"), cx);
    assert!(cx.update(|cx| rig.store.update(cx, |s, _| s.take_restore())).is_none());
    let grid = grid_with("adopted");
    cx.update(|cx| rig.store.update(cx, |s, cx| s.restored(&grid, false, cx)));
    settle(cx);
    let Some(LayoutCommand::Put { expected_revision, document, .. }) = next(&mut rig.sent) else { panic!("no write") };
    assert_eq!(expected_revision, 3);
    assert!(String::from_utf8_lossy(&document).contains("adopted"));
}

#[gpui::test]
fn a_change_made_before_the_first_read_is_saved_after_a_restore_that_gave_nothing(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    // The app adopted a session before the read answered; the debounce ended with the revision unknown.
    let grid = grid_with("adopted");
    changed(&rig.store, &grid, false, cx);
    settle(cx);
    assert!(next(&mut rig.sent).is_none());
    apply(&rig.store, loaded(1, 3, b"garbage"), cx);
    assert!(cx.update(|cx| rig.store.update(cx, |s, _| s.take_restore())).is_none());
    cx.update(|cx| rig.store.update(cx, |s, cx| s.restored(&grid, false, cx)));
    settle(cx);
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { expected_revision: 3, .. })));
}

#[gpui::test]
fn a_transient_write_failure_is_sent_again_once_after_the_delay(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    connect(&mut rig, cx);
    apply(&rig.store, loaded(1, 2, b""), cx);
    changed(&rig.store, &grid_with("mine"), true, cx);
    settle(cx);
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { .. })));
    apply(&rig.store, saved(Err("unavailable")), cx);
    assert!(next(&mut rig.sent).is_none());
    cx.executor().advance_clock(WRITE_RETRY + Duration::from_millis(10));
    cx.run_until_parked();
    assert!(matches!(next(&mut rig.sent), Some(LayoutCommand::Put { expected_revision: 2, .. })));
    // Failing again arms nothing.
    apply(&rig.store, saved(Err("unavailable")), cx);
    cx.executor().advance_clock(WRITE_RETRY * 2);
    cx.run_until_parked();
    assert!(next(&mut rig.sent).is_none());
}
