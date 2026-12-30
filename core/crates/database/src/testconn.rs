//! `Database::test_connection`: step-by-step connection test for PostgreSQL (FUG-672 part 2a).

use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::memory::Slot;
use crate::model::{Auth, Connection, Draft, Engine, SaveMode, ScopeKind, Secrets, SslMode, MAX_SECRET_BYTES};
use crate::pg::{self, wire::PgErr, PgStream};
use crate::ports::TunnelForward;
use crate::records;
use crate::save::{check_ssh, same_endpoint};
use crate::service::{locked, Database};
use crate::tls;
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
    fn ok(step: TestStep) -> Self {
        Self { step, status: TestStepStatus::Ok, error_code: None, tunnel_error_code: None }
    }

    fn failed(step: TestStep, code: Code) -> Self {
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
    let c = normalize(&draft)?;
    if c.engine == Engine::MySql {
        // TODO(FUG-672): implement MySQL/MariaDB connection testing (part 2b).
        return Err(Error::new(Code::Unavailable, "mysql connection test is not implemented yet"));
    }
    Ok(c)
}

fn fail_with(ev: StepEvent, server_message: String, emit: &mut impl FnMut(StepEvent)) -> TestResult {
    emit(ev.clone());
    TestResult { ok: false, failed: Some(ev), server_version: String::new(), server_message }
}

impl Database {
    /// Picks secrets for a test in strict precedence: request, then matching pending URL password
    /// (peeked, never consumed), then stored fallback only when `same_endpoint` holds.
    async fn test_secrets(&self, input: &TestInput, c: &Connection) -> Result<(Zeroizing<Vec<u8>>, Zeroizing<Vec<u8>>), Error> {
        let mut password = Zeroizing::new(input.secrets.password.reveal().clone());
        let mut key_password = Zeroizing::new(input.secrets.key_password.reveal().clone());
        if password.is_empty() && !input.pending_id.is_empty() {
            if let Some(pending) = self.memory.peek_pending(&input.pending_id, c, self.parts.clock.as_ref()) {
                *password = pending.reveal().clone();
            }
        }
        let need_password = password.is_empty() && c.auth == Auth::UserPassword;
        let need_key = key_password.is_empty() && !c.settings.ssl_key_path.is_empty();
        if c.id.is_empty() || (!need_password && !need_key) {
            return Ok((password, key_password));
        }
        let _one = self.writes.lock().await;
        let (stored, body) = self.load(&c.id, &input.workspace_id).await?;
        if !same_endpoint(c, &stored) {
            return Ok((password, key_password));
        }
        if need_password {
            if let Some(val) = self.read_stored_secret(&stored, &body, Slot::Password).await? {
                *password = val.to_vec();
            }
        }
        if need_key {
            if let Some(val) = self.read_stored_secret(&stored, &body, Slot::KeyPassword).await? {
                *key_password = val.to_vec();
            }
        }
        Ok((password, key_password))
    }

    async fn read_stored_secret(&self, stored: &Connection, body: &records::Body, slot: Slot) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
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
            SaveMode::Never => self.memory.take_provided(&stored.id, slot, self.parts.clock.as_ref()),
        };
        Ok(value.map(|v| Zeroizing::new(v.reveal().clone())))
    }

    /// Connects step by step (tunnel, TCP, SSL, auth, database, `SELECT 1` + `SHOW server_version`).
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
        let (password, key_password) = self.test_secrets(&input, &c).await?;
        if c.auth == Auth::UserPassword && password.is_empty() {
            let ev = StepEvent::failed(TestStep::Auth, Code::DatabasePasswordRequired);
            return Ok(fail_with(ev, String::new(), &mut emit));
        }

        let work = self.run_test_steps(&c, &input.workspace_id, &password, &key_password, &mut emit);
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
        password: &[u8],
        key_password: &[u8],
        emit: &mut impl FnMut(StepEvent),
    ) -> TestResult {
        // Tunnel step (holds forward until end of this function, dropped on every path).
        let _forward: Option<TunnelForward> = if !c.settings.ssh_config_id.is_empty() {
            let Some(ssh) = &self.parts.ssh else {
                let ev = StepEvent::failed(TestStep::Tunnel, Code::DatabaseTunnelFailed);
                return fail_with(ev, String::new(), emit);
            };
            match tokio::time::timeout(CONNECT_TIMEOUT, ssh.forward(&c.settings.ssh_config_id, workspace_id, &c.settings.host, c.port))
                .await
            {
                Ok(Ok(fwd)) => {
                    emit(StepEvent::ok(TestStep::Tunnel));
                    Some(fwd)
                }
                Ok(Err(err)) => {
                    let ev = StepEvent {
                        step: TestStep::Tunnel,
                        status: TestStepStatus::Failed,
                        error_code: Some(Code::DatabaseTunnelFailed),
                        tunnel_error_code: Some(err.code()),
                    };
                    return fail_with(ev, String::new(), emit);
                }
                Err(_) => {
                    let ev = StepEvent::failed(TestStep::Tunnel, Code::DatabaseTunnelFailed);
                    return fail_with(ev, String::new(), emit);
                }
            }
        } else {
            None
        };

        // TCP step.
        let tcp_res = match &_forward {
            Some(fwd) => tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(fwd.address())).await,
            None => tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((c.settings.host.as_str(), c.port))).await,
        };
        let stream = match tcp_res {
            Ok(Ok(s)) => {
                emit(StepEvent::ok(TestStep::Tcp));
                s
            }
            Ok(Err(_)) => return fail_with(StepEvent::failed(TestStep::Tcp, Code::DatabaseUnreachable), String::new(), emit),
            Err(_) => return fail_with(StepEvent::failed(TestStep::Tcp, Code::DatabaseTimeout), String::new(), emit),
        };

        // SSL step.
        let (mut pg_stream, leaf_der) = if c.ssl_mode == SslMode::Disable {
            emit(StepEvent::ok(TestStep::Ssl));
            (PgStream::Plain(stream), None)
        } else {
            let (conn_clone, home, kp) = (c.clone(), self.parts.home.clone(), Zeroizing::new(key_password.to_vec()));
            let cfg_res = tokio::task::spawn_blocking(move || tls::build_config_blocking(&conn_clone, &home, &kp)).await;
            let tls_cfg = match cfg_res {
                Ok(Ok(cfg)) => cfg,
                Ok(Err(err)) => {
                    let code = if err.code() == Code::DatabaseFileInvalid { Code::DatabaseFileInvalid } else { Code::DatabaseTLSFailed };
                    return fail_with(StepEvent::failed(TestStep::Ssl, code), String::new(), emit);
                }
                Err(_) => return fail_with(StepEvent::failed(TestStep::Ssl, Code::DatabaseTLSFailed), String::new(), emit),
            };
            match tokio::time::timeout(CONNECT_TIMEOUT, pg::upgrade_tls(stream, &c.settings.host, tls_cfg)).await {
                Ok(Ok(upgraded)) => {
                    emit(StepEvent::ok(TestStep::Ssl));
                    upgraded
                }
                Ok(Err(err)) => return fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
                Err(_) => return fail_with(StepEvent::failed(TestStep::Ssl, Code::DatabaseTimeout), String::new(), emit),
            }
        };

        // Auth + Database steps.
        let auth_res = tokio::time::timeout(CONNECT_TIMEOUT, pg::startup_and_auth(&mut pg_stream, c, password, leaf_der.as_deref())).await;
        match auth_res {
            Ok(Ok(())) => {
                emit(StepEvent::ok(TestStep::Auth));
                emit(StepEvent::ok(TestStep::Database));
            }
            Ok(Err(PgErr { step: TestStep::Database, code, server_message })) => {
                emit(StepEvent::ok(TestStep::Auth));
                return fail_with(StepEvent::failed(TestStep::Database, code), server_message, emit);
            }
            Ok(Err(err)) => return fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
            Err(_) => return fail_with(StepEvent::failed(TestStep::Auth, Code::DatabaseTimeout), String::new(), emit),
        }

        // Query step (`SELECT 1` + `SHOW server_version`).
        match tokio::time::timeout(CONNECT_TIMEOUT, pg::ping_and_terminate(&mut pg_stream, password)).await {
            Ok(Ok(server_version)) => {
                emit(StepEvent::ok(TestStep::Query));
                TestResult { ok: true, failed: None, server_version, server_message: String::new() }
            }
            Ok(Err(err)) => fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
            Err(_) => fail_with(StepEvent::failed(TestStep::Query, Code::DatabaseTimeout), String::new(), emit),
        }
    }
}
