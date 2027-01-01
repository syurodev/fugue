//! What the user does to Database connections (FUG-528): save, delete, duplicate, hand over a password, read
//! a pasted URL and test.
//!
//! What to keep:
//! - One write and one test at a time. A write's answer releases `busy` even behind a locked vault.
//! - A secret moves on to the command and is never stored here, in an event or in a failure.
//! - A write that failed may still have happened (a lost answer): the lists are read again either way.
//! - The sender in `DbTestRun` cancels the test when it is dropped, so letting the run go is the cancel.

use fugue_hostlink::{
    DatabaseCommand, DbAuth, DbConnection, DbEngine, DbParsedUrl, DbSave, DbSaveMode, DbScope, DbSecrets, DbSslMode, DbTestResult,
    DbTestStep, RpcFailure, SecretText,
};
use tokio::sync::oneshot;

use crate::database::DatabaseEvent;
use crate::database_errors::{failure, DbFailure, DbOp};
use crate::database_model::DatabaseState;
use crate::database_read::{DbNodeKey, DbRead, DbStatus};

/// A test has six steps; more from a newer host are not kept without end.
const MAX_TEST_STEPS: usize = 16;

/// The write that is under way.
pub struct DbWrite {
    pub(crate) ticket: u64,
    pub(crate) op: DbOp,
    pub(crate) workspace_id: String,
    pub(crate) id: String,
    /// A save that brings no password of its own and expects the one of a pasted URL.
    relies_on_url: bool,
}

impl DbWrite {
    pub fn op(&self) -> DbOp {
        self.op
    }

    /// Empty for a new connection.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// True for a save that counted on the password of a pasted URL and came back without one.
    fn lost_the_url_password(&self, written: &Result<Option<Box<DbConnection>>, RpcFailure>) -> bool {
        self.relies_on_url && matches!(written, Ok(Some(record)) if !record.has_password)
    }
}

/// The test of a connection, running or done.
pub struct DbTestRun {
    ticket: u64,
    id: String,
    steps: Vec<DbTestStep>,
    read: DbRead<DbTestResult>,
    _stop: Option<oneshot::Sender<()>>,
}

impl DbTestRun {
    /// What `test` returned: a form compares it to know that the run is its own.
    pub fn ticket(&self) -> u64 {
        self.ticket
    }

    /// The tested connection, empty for a new one.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn steps(&self) -> &[DbTestStep] {
        &self.steps
    }

    /// `Loading` while it runs; `Failed` when the call itself failed, not the test.
    pub fn status(&self) -> &DbStatus {
        self.read.status()
    }

    pub fn result(&self) -> Option<&DbTestResult> {
        self.read.value()
    }
}

/// The save counts on the password the host holds for a pasted URL: nothing typed or cleared, and a connection
/// that would keep one.
fn relies_on_url(save: &DbSave) -> bool {
    !save.secrets.pending_id.is_empty()
        && save.secrets.password.as_ref().is_none_or(SecretText::is_empty)
        && !save.clear_password
        && save.connection.auth == DbAuth::UserPassword
        && matches!(save.connection.save_mode, DbSaveMode::Forever | DbSaveMode::UntilRestart)
}

/// A setting this app does not know must not be sent back as if it were chosen.
fn is_complete(c: &DbConnection) -> bool {
    c.engine != DbEngine::Unknown
        && c.auth != DbAuth::Unknown
        && c.save_mode != DbSaveMode::Unknown
        && c.scope != DbScope::Unknown
        && c.ssl_mode != DbSslMode::Unknown
}

/// A workspace connection belongs to the workspace of the form; a global one to none.
fn placed(mut c: DbConnection, workspace_id: &str) -> DbConnection {
    c.workspace_id = if c.scope == DbScope::Workspace { workspace_id.to_owned() } else { String::new() };
    c
}

impl DatabaseState {
    pub fn busy(&self) -> Option<&DbWrite> {
        self.busy.as_ref()
    }

    pub fn test_run(&self) -> Option<&DbTestRun> {
        self.test.as_ref()
    }

    pub fn is_parsing(&self, ticket: u64) -> bool {
        self.parsing.contains(&ticket)
    }

    fn unlocked(&self, op: DbOp) -> Result<(), DbFailure> {
        if self.locked {
            return Err(failure("locked", op));
        }
        Ok(())
    }

    fn start_write(&mut self, op: DbOp, workspace_id: &str, id: &str) -> Result<u64, DbFailure> {
        self.unlocked(op)?;
        if self.busy.is_some() {
            return Err(failure("busy", op));
        }
        let ticket = self.next_ticket();
        self.asked(workspace_id);
        self.busy = Some(DbWrite { ticket, op, workspace_id: workspace_id.to_owned(), id: id.to_owned(), relies_on_url: false });
        Ok(ticket)
    }

    pub(crate) fn save(&mut self, workspace_id: &str, mut save: DbSave) -> Result<u64, DbFailure> {
        if !is_complete(&save.connection) {
            return Err(failure("unknown_setting", DbOp::Save));
        }
        let ticket = self.start_write(DbOp::Save, workspace_id, &save.connection.id)?;
        if let Some(write) = &mut self.busy {
            write.relies_on_url = relies_on_url(&save);
        }
        save.connection = placed(save.connection, workspace_id);
        self.commands.push(DatabaseCommand::Save { ticket, save: Box::new(save) });
        Ok(ticket)
    }

    pub(crate) fn delete(&mut self, workspace_id: &str, id: &str) -> Result<u64, DbFailure> {
        let ticket = self.start_write(DbOp::Delete, workspace_id, id)?;
        self.commands.push(DatabaseCommand::Delete { ticket, workspace_id: workspace_id.to_owned(), id: id.to_owned() });
        Ok(ticket)
    }

    pub(crate) fn duplicate(&mut self, workspace_id: &str, id: &str) -> Result<u64, DbFailure> {
        let ticket = self.start_write(DbOp::Duplicate, workspace_id, id)?;
        self.commands.push(DatabaseCommand::Duplicate { ticket, workspace_id: workspace_id.to_owned(), id: id.to_owned() });
        Ok(ticket)
    }

    pub(crate) fn provide_password(&mut self, workspace_id: &str, id: &str, secrets: DbSecrets) -> Result<u64, DbFailure> {
        let ticket = self.start_write(DbOp::Password, workspace_id, id)?;
        let (workspace_id, id) = (workspace_id.to_owned(), id.to_owned());
        self.commands.push(DatabaseCommand::ProvidePassword { ticket, workspace_id, id, secrets });
        Ok(ticket)
    }

    pub(crate) fn written(&mut self, ticket: u64, result: Result<Option<Box<DbConnection>>, RpcFailure>) -> bool {
        let Some(write) = self.busy.take_if(|w| w.ticket == ticket) else { return false };
        let mut id = write.id.clone();
        let password_missing = write.lost_the_url_password(&result);
        if let Ok(record) = &result {
            match (write.op, record) {
                (DbOp::Delete, _) => {
                    // Every workspace: a tree opened by names has nodes and no record.
                    for workspace_id in self.workspaces.keys().cloned().collect::<Vec<_>>() {
                        self.forget(&workspace_id, &id);
                    }
                }
                (DbOp::Password, _) => self.retry_failed(&write.workspace_id, &id),
                (_, Some(record)) => {
                    id = record.id.clone();
                    self.learn_written(record);
                }
                (_, None) => {}
            }
        }
        if write.op != DbOp::Password {
            self.reread_lists();
        }
        let result = result.map(|_| id).map_err(|e| failure(&e.code, write.op));
        self.events.push(DatabaseEvent::Settled { ticket, op: write.op, result, password_missing });
        true
    }

    /// The record of a save or a copy, for every workspace that sees it, before the lists are back.
    fn learn_written(&mut self, record: &DbConnection) {
        let sees = |workspace_id: &String| record.scope != DbScope::Workspace || *workspace_id == record.workspace_id;
        for workspace_id in self.workspaces.keys().filter(|id| sees(id)).cloned().collect::<Vec<_>>() {
            let known = self.detailed(&workspace_id, &record.id).is_some();
            // The answer may be from before a lock this state has heard of only through a list.
            let withheld = self.is_withheld(&workspace_id);
            self.learn_as(&workspace_id, record.clone(), withheld);
            // A tree opened by names has no record to compare with, and was read with the old settings.
            if !known {
                self.changed(&workspace_id, &record.id);
            }
        }
    }

    /// A password is taken by the next connection: what had failed tries again.
    fn retry_failed(&mut self, workspace_id: &str, id: &str) {
        let Some(workspace) = self.workspaces.get_mut(workspace_id) else { return };
        // A read sent before the password was handed over may still answer that it needs one.
        for (_, node) in workspace.nodes.iter_mut().filter(|(key, node)| key.id() == id && node.is_loading()) {
            node.again = node.ticket != 0;
        }
        let failed: Vec<DbNodeKey> = workspace
            .open
            .iter()
            .filter(|key| key.id() == id && workspace.nodes.get(*key).is_some_and(|n| matches!(n.status, DbStatus::Failed(_))))
            .cloned()
            .collect();
        for key in failed {
            self.read_node(workspace_id, &key);
        }
    }

    pub(crate) fn parse_url(&mut self, url: SecretText) -> Result<u64, DbFailure> {
        self.unlocked(DbOp::ParseUrl)?;
        let ticket = self.next_ticket();
        self.parsing.insert(ticket);
        self.commands.push(DatabaseCommand::ParseUrl { ticket, url });
        Ok(ticket)
    }

    pub(crate) fn url_parsed(&mut self, ticket: u64, result: Result<Box<DbParsedUrl>, RpcFailure>) -> bool {
        let waited = self.parsing.remove(&ticket);
        if waited {
            let result = result.map_err(|e| failure(&e.code, DbOp::ParseUrl));
            self.events.push(DatabaseEvent::UrlRead { ticket, result });
        }
        waited
    }

    /// Every form that waits for its URL hears why no answer comes.
    pub(crate) fn end_parsing(&mut self, code: &str) {
        for ticket in std::mem::take(&mut self.parsing) {
            self.events.push(DatabaseEvent::UrlRead { ticket, result: Err(failure(code, DbOp::ParseUrl)) });
        }
    }

    pub(crate) fn end_writes_and_test(&mut self) {
        if let Some(write) = self.busy.take() {
            let result = Err(failure("unavailable", write.op));
            self.events.push(DatabaseEvent::Settled { ticket: write.ticket, op: write.op, result, password_missing: false });
        }
        if let Some(run) = self.test.as_mut().filter(|run| run.read.is_loading()) {
            run.read.fail(failure("unavailable", DbOp::Test));
            run._stop = None;
        }
        self.end_parsing("unavailable");
    }

    /// Starts a test of the form's connection, saved or not. It replaces the one before.
    pub(crate) fn test(&mut self, workspace_id: &str, connection: DbConnection, secrets: DbSecrets) -> Result<u64, DbFailure> {
        self.unlocked(DbOp::Test)?;
        if !is_complete(&connection) {
            return Err(failure("unknown_setting", DbOp::Test));
        }
        let ticket = self.next_ticket();
        let (stop, stopped) = oneshot::channel();
        let mut read = DbRead::default();
        read.begin(ticket);
        self.test = Some(DbTestRun { ticket, id: connection.id.clone(), steps: Vec::new(), read, _stop: Some(stop) });
        let connection = Box::new(placed(connection, workspace_id));
        let workspace_id = workspace_id.to_owned();
        self.commands.push(DatabaseCommand::Test { ticket, workspace_id, connection, secrets, stop: stopped });
        Ok(ticket)
    }

    /// Only the run of this ticket: a form must not end the test another one started since.
    pub(crate) fn cancel_test(&mut self, ticket: u64) -> bool {
        self.test.take_if(|run| run.ticket == ticket).is_some()
    }

    /// The tested connection changed or is gone: what the test says is about another one. A new connection
    /// has no id and is never changed by a list.
    pub(crate) fn drop_test_of(&mut self, id: &str) {
        self.test.take_if(|run| run.id == id);
    }

    pub(crate) fn test_step(&mut self, ticket: u64, step: DbTestStep) -> bool {
        let run = self.test.as_mut().filter(|run| run.read.takes(ticket) && run.steps.len() < MAX_TEST_STEPS);
        run.map(|run| run.steps.push(step)).is_some()
    }

    pub(crate) fn test_done(&mut self, ticket: u64, result: Result<Box<DbTestResult>, RpcFailure>) -> bool {
        let Some(run) = self.test.as_mut().filter(|run| run.read.takes(ticket)) else { return false };
        run._stop = None;
        match result {
            Ok(result) => {
                if let Some(failed) = result.failed.as_ref().filter(|f| !run.steps.iter().any(|s| s.step == f.step)) {
                    run.steps.push(failed.clone());
                }
                run.read.set(*result);
            }
            Err(e) => run.read.fail(failure(&e.code, DbOp::Test)),
        }
        true
    }
}
