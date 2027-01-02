//! The Database store (FUG-528): a GPUI model over `DatabaseState` that sends what the state asks for to the
//! link and tells the views what ended. The state is in `database_model.rs`, `database_tree.rs` and
//! `database_actions.rs`, the wording in `database_errors.rs`.
//!
//! For the views:
//! - Every call names the workspace the window shows. Observe the store and read `state()`.
//! - `save`, `delete`, `duplicate`, `provide_password`, `parse_url` and `test` give a ticket, or the failure
//!   when nothing was sent. The end of a write and of a URL comes as a `DatabaseEvent` with that ticket; a
//!   test is read from `state().test_run()`.
//! - A form keeps its draft and its password fields itself. A secret is built from a field at the call.
//! - On `DatabaseEvent::Available` ask again for what you show (`read_connection`, `open`). The store reads only
//!   the lists again by itself: what was asked behind a lock or lost with the host is gone or stays failed.
//! - When a save ends with `password_missing`, tell the user to paste the URL or type the password again.
//! - The store keeps the `MAX_WORKSPACES` (`database_model.rs`) workspaces asked for last. One that shows
//!   `NotRead` again is asked for again.
//!
//! What to keep: after every call into the state, `flush`.

#[cfg(feature = "test-support")]
use fugue_hostlink::DatabaseCommand;
use fugue_hostlink::{Command, DatabaseUpdate, DbConnection, DbFkJump, DbParsedUrl, DbSave, DbSecrets, Handle, SecretText};
use gpui::{Context, EventEmitter};

use crate::database_errors::{DbFailure, DbOp};
use crate::database_model::DatabaseState;
use crate::database_read::DbNodeKey;
use crate::database_table::DbTableKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatabaseEvent {
    /// A write ended. `Ok` holds the connection's id: the new one after a create or a copy.
    /// `password_missing`: a save that counted on the password of a pasted URL stands, but without a password.
    /// The host gives that password to one save only, also to one that then fails.
    Settled { ticket: u64, op: DbOp, result: Result<String, DbFailure>, password_missing: bool },
    /// A pasted URL was read, or could not be.
    UrlRead { ticket: u64, result: Result<Box<DbParsedUrl>, DbFailure> },
    /// The vault opened or the host is back: ask again for what you show.
    Available,
}

pub struct DatabaseStore {
    state: DatabaseState,
    /// `None` in demo mode: every read fails as if the host were gone.
    pub(crate) host: Option<Handle>,
    /// A test stands in for the host: what is asked stays waiting until the test answers it (`database_fake.rs`).
    #[cfg(feature = "test-support")]
    pub(crate) held: bool,
    /// What a held store would have sent.
    #[cfg(feature = "test-support")]
    pub(crate) sent: Vec<DatabaseCommand>,
}

impl EventEmitter<DatabaseEvent> for DatabaseStore {}

impl DatabaseStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self {
            state: DatabaseState::default(),
            host,
            #[cfg(feature = "test-support")]
            held: false,
            #[cfg(feature = "test-support")]
            sent: Vec::new(),
        }
    }

    pub fn state(&self) -> &DatabaseState {
        &self.state
    }

    fn flush_commands(&mut self) -> bool {
        let mut disconnected = false;
        for command in std::mem::take(&mut self.state.commands) {
            #[cfg(feature = "test-support")]
            if self.held {
                self.sent.push(command);
                continue;
            }
            if !self.host.as_ref().is_some_and(|host| host.send(Command::Database(command))) {
                disconnected |= self.state.disconnected();
            }
        }
        disconnected
    }

    fn flush(&mut self, cx: &mut Context<Self>) {
        self.flush_commands();
        for event in std::mem::take(&mut self.state.events) {
            cx.emit(event);
        }
        cx.notify();
    }

    pub(crate) fn run<R>(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut DatabaseState) -> R) -> R {
        let out = change(&mut self.state);
        self.flush(cx);
        out
    }

    /// For what may change nothing: a late answer, a lock or a lost host told twice. No view redraws for those.
    fn run_if_changed(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut DatabaseState) -> bool) {
        if change(&mut self.state) {
            self.flush(cx);
        } else if !self.state.commands.is_empty() && self.flush_commands() {
            for event in std::mem::take(&mut self.state.events) {
                cx.emit(event);
            }
            cx.notify();
        }
    }

    /// Reads the connections of a workspace. The store then keeps them fresh by itself.
    pub fn read_list(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        self.run(cx, |s| s.read_list(workspace_id));
    }

    /// While on, a list that is asked for is not a person's: a connection it changes folds its open nodes instead of
    /// reading them from its server again.
    pub fn set_quiet(&mut self, on: bool) {
        self.state.quiet = on;
    }

    /// Reads one connection by id, with or without a list.
    pub fn read_connection(&mut self, workspace_id: &str, id: &str, cx: &mut Context<Self>) {
        self.run(cx, |s| s.read_connection(workspace_id, id));
    }

    pub fn open(&mut self, workspace_id: &str, key: &DbNodeKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.open(workspace_id, key));
    }

    pub fn close(&mut self, workspace_id: &str, key: &DbNodeKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.close(workspace_id, key));
    }

    pub fn refresh(&mut self, workspace_id: &str, key: &DbNodeKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.refresh(workspace_id, key));
    }

    pub fn save(&mut self, workspace_id: &str, save: DbSave, cx: &mut Context<Self>) -> Result<u64, DbFailure> {
        self.run(cx, |s| s.save(workspace_id, save))
    }

    pub fn delete(&mut self, workspace_id: &str, id: &str, cx: &mut Context<Self>) -> Result<u64, DbFailure> {
        self.run(cx, |s| s.delete(workspace_id, id))
    }

    pub fn duplicate(&mut self, workspace_id: &str, id: &str, cx: &mut Context<Self>) -> Result<u64, DbFailure> {
        self.run(cx, |s| s.duplicate(workspace_id, id))
    }

    /// The password of a connection that saves none, for its next use.
    pub fn provide_password(&mut self, workspace_id: &str, id: &str, secrets: DbSecrets, cx: &mut Context<Self>) -> Result<u64, DbFailure> {
        self.run(cx, |s| s.provide_password(workspace_id, id, secrets))
    }

    pub fn parse_url(&mut self, url: SecretText, cx: &mut Context<Self>) -> Result<u64, DbFailure> {
        self.run(cx, |s| s.parse_url(url))
    }

    pub fn test(
        &mut self,
        workspace_id: &str,
        connection: DbConnection,
        secrets: DbSecrets,
        cx: &mut Context<Self>,
    ) -> Result<u64, DbFailure> {
        self.run(cx, |s| s.test(workspace_id, connection, secrets))
    }

    /// Ends the run of this ticket; with another run under way it does nothing.
    pub fn cancel_test(&mut self, ticket: u64, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.cancel_test(ticket));
    }

    /// Reads the SSH configurations the form of a connection offers.
    pub fn read_ssh_choices(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.read_ssh_choices(workspace_id));
    }

    /// Reads the databases of a saved connection's server, for its form.
    pub fn read_databases(&mut self, workspace_id: &str, id: &str, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.read_databases(workspace_id, id));
    }

    /// Reads every schema of a saved connection's server, hidden ones too.
    pub fn read_all_schemas(&mut self, workspace_id: &str, id: &str, database: &str, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.read_all_schemas(workspace_id, id, database));
    }

    pub fn open_table(&mut self, key: DbTableKey, fk_jump: Option<DbFkJump>, cx: &mut Context<Self>) {
        self.run(cx, |s| s.open_table(key, fk_jump));
    }

    pub fn close_table(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.close_table(key));
    }

    pub fn reload_table(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.reload_table(key));
    }

    pub fn browse_table(&mut self, key: &DbTableKey, filter: String, cx: &mut Context<Self>) {
        self.run(cx, |s| s.browse_table(key, filter));
    }

    pub fn sort_table(&mut self, key: &DbTableKey, column_index: u32, cx: &mut Context<Self>) {
        self.run(cx, |s| s.sort_table(key, column_index));
    }

    pub fn fetch_next_page(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.fetch_next_page(key));
    }

    pub fn acknowledge_warning(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.acknowledge_warning(key));
    }

    pub fn dismiss_warning(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.dismiss_warning(key));
    }

    pub fn count_rows(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run(cx, |s| s.count_rows(key));
    }

    pub fn cancel_count(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.cancel_count(key));
    }

    pub fn cancel_query(&mut self, key: &DbTableKey, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.cancel_query(key));
    }

    /// Folds in what the link reported.
    pub(crate) fn apply(&mut self, update: DatabaseUpdate, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.apply(update));
    }

    pub(crate) fn set_vault_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.run_if_changed(cx, |s| s.set_vault_locked(locked));
    }

    pub(crate) fn disconnected(&mut self, cx: &mut Context<Self>) {
        self.run_if_changed(cx, DatabaseState::disconnected);
    }

    /// The host is back: the lists that were asked for are read again and the views are told to ask.
    pub(crate) fn reconnected(&mut self, cx: &mut Context<Self>) {
        self.run(cx, DatabaseState::reconnected);
    }
}

#[cfg(test)]
#[path = "database_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "database_wiring_tests.rs"]
mod wiring_tests;
