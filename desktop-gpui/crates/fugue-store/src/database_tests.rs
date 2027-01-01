//! The store: what it sends, what it tells, and that nothing waits without a host.

use fugue_hostlink::{Command, DatabaseCommand, DbSecrets, Handle};
use gpui::{AppContext, Entity, TestAppContext};

use super::*;
use crate::database_read::DbStatus;
use crate::database_test_support::*;

fn store(cx: &mut TestAppContext, host: Option<Handle>) -> Entity<DatabaseStore> {
    cx.update(|cx| cx.new(|_| DatabaseStore::new(host)))
}

#[gpui::test]
fn commands_go_to_the_link_and_the_end_of_a_write_is_told(cx: &mut TestAppContext) {
    let (handle, mut sent) = Handle::watched();
    let store = store(cx, Some(handle));
    let (told, mut events) = tokio::sync::mpsc::unbounded_channel();
    let _watch = cx.update(|cx| {
        cx.subscribe(&store, move |_, event: &DatabaseEvent, _| {
            let _ = told.send(event.clone());
        })
    });

    let ticket = store.update(cx, |s, cx| s.delete(W1, "a", cx)).unwrap();
    assert!(matches!(sent.try_recv(), Ok(Command::Database(DatabaseCommand::Delete { .. }))));
    store.update(cx, |s, cx| s.apply(DatabaseUpdate::Written { ticket, result: Ok(None) }, cx));
    cx.run_until_parked();
    let done = DatabaseEvent::Settled { ticket, op: DbOp::Delete, result: Ok("a".to_owned()), password_missing: false };
    assert_eq!(events.try_recv(), Ok(done));
}

#[gpui::test]
fn without_a_link_nothing_stays_loading(cx: &mut TestAppContext) {
    for host in [None, Some(Handle::closed())] {
        let store = store(cx, host);
        store.update(cx, |s, cx| s.read_list(W1, cx));
        store.update(cx, |s, cx| s.open(W1, &schema_key("a"), cx));
        store.update(cx, |s, cx| s.test(W1, conn(""), DbSecrets::default(), cx)).unwrap();
        store.read_with(cx, |s, _| {
            assert!(matches!(s.state().list_status(W1), DbStatus::Failed(_)));
            assert!(matches!(s.state().node_status(W1, &schema_key("a")), DbStatus::Failed(_)));
            assert!(matches!(s.state().test_run().unwrap().status(), DbStatus::Failed(_)));
        });
    }
}
