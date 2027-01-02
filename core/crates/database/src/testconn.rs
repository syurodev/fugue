//! `Database::test_connection`: step-by-step connection test for PostgreSQL and MySQL/MariaDB.

use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::connect::{connect_once, OwnedSecrets, RawConn};
use crate::memory::Slot;
use crate::model::{Auth, Connection, Draft, SaveMode, ScopeKind, Secrets, MAX_SECRET_BYTES};
use crate::mysql;
use crate::pg;
use crate::save::{check_ssh, same_endpoint};
use crate::service::{locked, Database};
use crate::validate::{invalid, normalize};

/// Bounds one connection attempt (tunnel, TCP, TLS, auth, query).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// One stage of a connection test, in the order `TestConnection` reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStep {
    Tunnel,
    Tcp,
    Ssl,
    Auth,
    Database,
    Query,
}

/// Outcome of one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStepStatus {
    Ok,
    Failed,
}

/// Progress event for a single step. Never carries a host, user or password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepEvent {
    pub step: TestStep,
    pub status: TestStepStatus,
    pub error_code: Option<Code>,
    pub tunnel_error_code: Option<Code>,
}

impl StepEvent {
    pub(crate) fn ok(step: TestStep) -> Self {
        Self { step, status: TestStepStatus::Ok, error_code: None, tunnel_error_code: None }
    }

    pub(crate) fn failed(step: TestStep, code: Code) -> Self {
        Self { step, status: TestStepStatus::Failed, error_code: Some(code), tunnel_error_code: None }
    }
}

/// Final outcome closing a `TestConnection` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    pub ok: bool,
    pub failed: Option<StepEvent>,
    pub server_version: String,
    pub server_message: String,
}

/// Input for `Database::test_connection`.
#[derive(Default)]
pub struct TestInput {
    pub draft: Draft,
    pub workspace_id: String,
    pub secrets: Secrets,
    pub pending_id: String,
}

fn prepare_test(input: &TestInput) -> Result<Connection, Error> {
    if [&input.secrets.password, &input.secrets.key_password].iter().any(|s| s.reveal().len() > MAX_SECRET_BYTES) {
        return Err(invalid("a secret must be at most 4096 bytes"));
    }
    let mut draft = input.draft.clone();
    if draft.settings.name.is_empty() {
        draft.settings.name = "test".to_owned();
    }
    if draft.settings.env_label.is_empty() {
        draft.settings.env_label = "dev".to_owned();
    }
    if draft.scope_kind.is_none() {
        if input.workspace_id.is_empty() {
            draft.scope_kind = Some(ScopeKind::Global);
        } else {
            draft.scope_kind = Some(ScopeKind::Workspace);
            draft.workspace_id = input.workspace_id.clone();
        }
    }
    normalize(&draft)
}

pub(crate) fn fail_with(ev: StepEvent, server_message: String, emit: &mut impl FnMut(StepEvent)) -> TestResult {
    emit(ev.clone());
    TestResult { ok: false, failed: Some(ev), server_version: String::new(), server_message }
}

impl Database {
    /// Picks secrets for a test in strict precedence: request, then matching pending URL password
    /// (peeked, never consumed), then stored fallback only when `same_endpoint` holds.
    async fn test_secrets(&self, input: &TestInput, c: &Connection) -> Result<OwnedSecrets, Error> {
        let mut secrets = OwnedSecrets {
            password: Zeroizing::new(input.secrets.password.reveal().clone()),
            key_password: Zeroizing::new(input.secrets.key_password.reveal().clone()),
        };
        if secrets.password.is_empty() && !input.pending_id.is_empty() {
            if let Some(pending) = self.memory.peek_pending(&input.pending_id, c, self.parts.clock.as_ref()) {
                *secrets.password = pending.reveal().clone();
            }
        }
        let need_password = secrets.password.is_empty() && c.auth == Auth::UserPassword;
        let need_key_password = secrets.key_password.is_empty() && !c.settings.ssl_key_path.is_empty();
        if c.id.is_empty() || (!need_password && !need_key_password) {
            return Ok(secrets);
        }
        let _one = self.writes.lock().await;
        let (stored, body) = self.load(&c.id, &input.workspace_id).await?;
        if !same_endpoint(c, &stored) {
            return Ok(secrets);
        }
        if need_password {
            if let Some(val) = self.read_stored_secret(&stored, &body, Slot::Password).await? {
                *secrets.password = val.to_vec();
            }
        }
        if need_key_password {
            if let Some(val) = self.read_stored_secret(&stored, &body, Slot::KeyPassword).await? {
                *secrets.key_password = val.to_vec();
            }
        }
        Ok(secrets)
    }

    async fn read_stored_secret(
        &self,
        stored: &Connection,
        body: &crate::records::Body,
        slot: Slot,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        let value = match stored.save_mode {
            SaveMode::Forever => {
                let reference = match slot {
                    Slot::Password => &body.password_ref,
                    Slot::KeyPassword => &body.key_password_ref,
                };
                if reference.is_empty() {
                    return Ok(None);
                }
                let read = self.parts.secrets.open(fugue_secretstore::Owner::Database, reference).await;
                Some(read.map_err(|e| Error::new(e.code(), "read database secret failed"))?)
            }
            SaveMode::UntilRestart => self.memory.kept(&stored.id, slot),
            SaveMode::Never => self.memory.peek_provided(&stored.id, slot, self.parts.clock.as_ref()),
        };
        Ok(value.map(|v| Zeroizing::new(v.reveal().clone())))
    }

    /// Peeks a secret of `c` without consuming a one-time `SaveMode::Never` secret, falling
    /// back to an open pool's held secret. Refuses if the stored record no longer matches `c`'s
    /// endpoint.
    pub(crate) async fn peek_secret(&self, c: &Connection, slot: Slot) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        let _one = self.writes.lock().await;
        let (stored, body) = self.load(&c.id, &c.scope.workspace_id).await?;
        if !same_endpoint(&stored, c) || !same_endpoint(c, &stored) {
            return Err(Error::new(Code::FailedPrecondition, "the database connection changed"));
        }
        let value = self.read_stored_secret(&stored, &body, slot).await?;
        if value.is_some() {
            return Ok(value);
        }
        Ok(self.pools.open_secret(&stored, slot))
    }

    /// Connects step by step (tunnel, TCP, SSL, auth, database, ping query).
    /// Never returns a password, DSN, host or user in errors or results.
    pub async fn test_connection(
        &self,
        input: TestInput,
        cancel: CancellationToken,
        mut emit: impl FnMut(StepEvent) + Send,
    ) -> Result<TestResult, Error> {
        let c = prepare_test(&input)?;
        let epoch = self.require_unlocked()?;
        let guard = self.running_tests.register(cancel.child_token());
        let test_cancel = guard.token().clone();
        self.parts.vault.with_unlocked(&epoch, || Ok(()))?;

        if !c.settings.ssh_config_id.is_empty() {
            let (ssh, check_conn) = (self.parts.ssh.clone(), c.clone());
            self.db(move |conn| check_ssh(ssh.as_deref(), conn, &check_conn)).await?;
        }
        let secrets = self.test_secrets(&input, &c).await?;
        if c.auth == Auth::UserPassword && secrets.password.is_empty() {
            let ev = StepEvent::failed(TestStep::Auth, Code::DatabasePasswordRequired);
            return Ok(fail_with(ev, String::new(), &mut emit));
        }

        let work = self.run_test_steps(&c, &input.workspace_id, &secrets, &mut emit);
        let outcome = tokio::select! {
            res = work => Ok(res),
            () = test_cancel.cancelled() => Err(locked()),
        };
        // Distinguish vault-lock cancellation from caller cancellation.
        if test_cancel.is_cancelled() && !cancel.is_cancelled() {
            return Err(locked());
        }
        outcome
    }

    async fn run_test_steps(
        &self,
        c: &Connection,
        workspace_id: &str,
        secrets: &OwnedSecrets,
        emit: &mut impl FnMut(StepEvent),
    ) -> TestResult {
        let conn = match connect_once(self.parts.ssh.as_deref(), c, workspace_id, secrets.as_conn(), &self.parts.home, 1, emit).await {
            Ok(conn) => conn,
            Err(fail) => return fail_with(fail.step_event(), fail.server_message, emit),
        };
        let ping_res = match conn.raw {
            RawConn::Postgres { mut stream, .. } => {
                tokio::time::timeout(CONNECT_TIMEOUT, pg::ping_and_terminate(&mut stream, &secrets.password)).await
            }
            RawConn::MySql { mut io, deprecate_eof } => {
                tokio::time::timeout(CONNECT_TIMEOUT, mysql::query::ping_and_quit(&mut io, deprecate_eof, &secrets.password)).await
            }
        };
        match ping_res {
            Ok(Ok(server_version)) => {
                emit(StepEvent::ok(TestStep::Query));
                TestResult { ok: true, failed: None, server_version, server_message: String::new() }
            }
            Ok(Err(err)) => fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
            Err(_) => fail_with(StepEvent::failed(TestStep::Query, Code::DatabaseTimeout), String::new(), emit),
        }
    }
}
