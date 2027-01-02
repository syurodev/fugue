//! The session store hands the link's and the vault's news to the Database store.

use fugue_hostlink::{DatabaseCommand, DbListing, LinkState, Update, VaultStatus, VaultUpdate};
use gpui::{AppContext as _, Entity, TestAppContext};

use super::*;
use crate::database_read::DbStatus;
use crate::database_test_support::*;
use crate::store::SessionStore;

struct Wired {
    session: Entity<SessionStore>,
    database: Entity<DatabaseStore>,
    sent: tokio::sync::mpsc::UnboundedReceiver<Command>,
}

impl Wired {
    fn apply(&self, update: Update, cx: &mut TestAppContext) {
        self.session.update(cx, |s, cx| s.apply(update, cx));
    }

    /// The ticket of the newest Database command that was sent.
    fn ticket(&mut self) -> u64 {
        let sent = std::iter::from_fn(|| self.sent.try_recv().ok());
        let newest = sent
            .filter_map(|command| match command {
                Command::Database(command) => Some(ticket(&command)),
                _ => None,
            })
            .last();
        let Some(newest) = newest else { panic!("expected a Database command") };
        newest
    }

    fn check(&self, cx: &mut TestAppContext, holds: impl FnOnce(&DatabaseState)) {
        self.database.read_with(cx, |d, _| holds(d.state()));
    }
}

fn vault(seq: u64, state: &str) -> Update {
    let status = VaultStatus { state: state.into(), ..Default::default() };
    Update::Vault(VaultUpdate::Status { seq, result: Ok(status) })
}

#[gpui::test]
fn the_vault_and_the_link_reach_the_database_store(cx: &mut TestAppContext) {
    let (handle, sent) = Handle::watched();
    let session = cx.new(|cx| SessionStore::linked(handle, None, cx));
    let database = session.read_with(cx, |s, _| s.database().clone());
    let mut wired = Wired { session, database, sent };
    let connected = || Update::Link(LinkState::Connected { host_version: "1".into() });
    let listing = || Ok(DbListing { connections: vec![conn("a")], details_withheld: false });
    wired.apply(connected(), cx);
    wired.database.update(cx, |d, cx| d.read_list(W1, cx));
    let ticket = wired.ticket();
    wired.apply(Update::Database(DatabaseUpdate::Listed { ticket, result: listing() }), cx);

    wired.apply(vault(1, "locked"), cx);
    wired.check(cx, |s| {
        assert!(s.is_withheld(W1));
        assert_eq!(s.connections(W1).map(|c| c.host.as_str()).collect::<Vec<_>>(), [""]);
    });

    wired.apply(vault(2, "unlocked"), cx);
    let ticket = wired.ticket();
    wired.apply(Update::Database(DatabaseUpdate::Listed { ticket, result: listing() }), cx);
    wired.check(cx, |s| assert!(!s.is_withheld(W1)));
    wired.database.update(cx, |d, cx| d.open(W1, &schema_key("a"), cx));
    wired.check(cx, |s| assert_eq!(s.node_status(W1, &schema_key("a")), &DbStatus::Loading));

    wired.apply(Update::Link(LinkState::Disconnected), cx);
    wired.check(cx, |s| assert!(matches!(s.node_status(W1, &schema_key("a")), DbStatus::Failed(_))));

    wired.ticket();
    wired.apply(connected(), cx);
    wired.check(cx, |s| assert_eq!(s.list_status(W1), &DbStatus::Loading));
}

#[gpui::test]
fn a_view_is_not_redrawn_for_what_changes_nothing(cx: &mut TestAppContext) {
    let (handle, _sent) = Handle::watched();
    let store = cx.new(|_| DatabaseStore::new(Some(handle)));
    let (drawn, mut draws) = tokio::sync::mpsc::unbounded_channel();
    let _watch = cx.update(|cx| {
        cx.observe(&store, move |_, _| {
            let _ = drawn.send(());
        })
    });
    let mut redraws = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        std::iter::from_fn(|| draws.try_recv().ok()).count()
    };

    store.update(cx, |d, cx| d.set_vault_locked(true, cx));
    assert_eq!(redraws(cx), 1);
    store.update(cx, |d, cx| d.set_vault_locked(true, cx));
    store.update(cx, |d, cx| d.disconnected(cx));
    store.update(cx, |d, cx| d.apply(DatabaseUpdate::Refreshed { ticket: 7, result: Ok(()) }, cx));
    store.update(cx, |d, cx| d.cancel_test(7, cx));
    assert_eq!(redraws(cx), 0);
}

#[gpui::test]
fn abandoned_open_flushes_close_session_through_apply(cx: &mut TestAppContext) {
    let (handle, mut sent) = Handle::watched();
    let store = cx.new(|_| DatabaseStore::new(Some(handle)));
    let mut pg = conn("pg1");
    pg.database = "shop".to_owned();
    store.update(cx, |d, cx| d.read_list(W1, cx));
    let Some(Command::Database(DatabaseCommand::List { ticket: list_ticket, .. })) = sent.try_recv().ok() else {
        panic!("expected List");
    };
    let listing = DbListing { connections: vec![pg], details_withheld: false };
    store.update(cx, |d, cx| d.apply(DatabaseUpdate::Listed { ticket: list_ticket, result: Ok(listing) }, cx));

    let key = crate::database_table::DbTableKey {
        owner: 1,
        workspace_id: W1.to_owned(),
        connection_id: "pg1".to_owned(),
        database: "shop".to_owned(),
        schema: "public".to_owned(),
        object: "orders".to_owned(),
    };
    store.update(cx, |d, cx| d.open_table(key.clone(), None, cx));
    let Some(Command::Database(DatabaseCommand::OpenSession { ticket: open_ticket, .. })) = sent.try_recv().ok() else {
        panic!("expected OpenSession");
    };

    store.update(cx, |d, cx| d.close_table(&key, cx));
    assert!(sent.try_recv().is_err(), "no session id yet to close");

    store.update(cx, |d, cx| {
        d.apply(DatabaseUpdate::SessionOpened { ticket: open_ticket, result: Ok("sess-abandoned".to_owned()) }, cx);
    });
    match sent.try_recv() {
        Ok(Command::Database(DatabaseCommand::CloseSession { session_id, .. })) => {
            assert_eq!(session_id, "sess-abandoned");
        }
        Ok(Command::Database(_)) => panic!("expected CloseSession for abandoned open"),
        Ok(_) => panic!("expected Database CloseSession command"),
        Err(err) => panic!("expected CloseSession for abandoned open, got {err}"),
    }
    assert!(store.read_with(cx, |d, _| d.state().commands.is_empty()));
}
