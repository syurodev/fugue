//! Host-level `fugue_db_test` API for agents.
//!
//! Tests the saved connection strictly as stored without opening a pool: no endpoint, secret, or
//! pending id comes from the caller. Never prompts (missing credentials fail closed), never
//! exposes `server_message`, host, port, user, SSH data, or certificate text, strips hidden
//! characters from `server_version` before masking and cutting, and runs the DBA-09 role check.

use std::fmt;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::exec::{finish_conn, refuse_if_cancelled};
use super::policy::{refuse, AgentLimits, REFUSE_CONN_CHANGED, REFUSE_LOCKED_OR_ENDED, REFUSE_MYSQL, REFUSE_UNTRUSTED};
use super::redact::{mask_text, AgentTextMask};
use super::role::check_pg_role;
use crate::connect::{connect_once, OwnedSecrets, RawConn};
use crate::memory::Slot;
use crate::model::{Auth, Connection, Engine};
use crate::pg;
use crate::save::check_ssh;
use crate::scrub::{strip_hidden, MAX_VERSION_BYTES};
use crate::service::Database;
use crate::testconn::{StepEvent, TestStep, TestStepStatus};

/// Safe projection of one connection-test step (never carries host, user, or server text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentTestStep {
    pub name: &'static str,
    pub status: &'static str,
    pub error_code: Option<Code>,
    pub tunnel_error_code: Option<Code>,
}

/// Safe outcome of [`Database::agent_test`]. `Debug` omits `server_version`.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentTestResult {
    pub ok: bool,
    pub steps: Vec<AgentTestStep>,
    pub server_version: String,
    pub role_note: Option<String>,
}

impl fmt::Debug for AgentTestResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentTestResult")
            .field("ok", &self.ok)
            .field("steps_len", &self.steps.len())
            .field("has_version", &!self.server_version.is_empty())
            .field("has_role_note", &self.role_note.is_some())
            .finish()
    }
}

fn step_name(step: TestStep) -> &'static str {
    match step {
        TestStep::Tunnel => "tunnel",
        TestStep::Tcp => "tcp",
        TestStep::Ssl => "ssl",
        TestStep::Auth => "auth",
        TestStep::Database => "database",
        TestStep::Query => "query",
    }
}

fn to_agent_step(ev: StepEvent) -> AgentTestStep {
    AgentTestStep {
        name: step_name(ev.step),
        status: match ev.status {
            TestStepStatus::Ok => "ok",
            TestStepStatus::Failed => "failed",
        },
        error_code: ev.error_code,
        tunnel_error_code: ev.tunnel_error_code,
    }
}

fn cut_utf8(s: &str, limit: usize) -> &str {
    if s.len() <= limit {
        return s;
    }
    let mut end = limit;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn failed_result(steps: Vec<AgentTestStep>) -> AgentTestResult {
    AgentTestResult { ok: false, steps, server_version: String::new(), role_note: None }
}

async fn run_test_on_conn(
    db: &Arc<Database>,
    conn: &Connection,
    workspace_id: &str,
    secrets: &OwnedSecrets,
    mask: Option<&AgentTextMask>,
) -> Result<AgentTestResult, Error> {
    if conn.engine != Engine::Postgres {
        return Err(refuse(REFUSE_MYSQL));
    }
    let mut steps = Vec::new();
    if !conn.settings.ssh_config_id.is_empty() {
        let (ssh, check_conn) = (db.parts.ssh.clone(), conn.clone());
        if let Err(err) = db.db(move |sqlite| check_ssh(ssh.as_deref(), sqlite, &check_conn)).await {
            steps.push(to_agent_step(StepEvent::failed(TestStep::Tunnel, err.code())));
            return Ok(failed_result(steps));
        }
    }
    if conn.auth == Auth::UserPassword && secrets.password.is_empty() {
        steps.push(to_agent_step(StepEvent::failed(TestStep::Auth, Code::DatabasePasswordRequired)));
        return Ok(failed_result(steps));
    }
    let mut emit = |ev: StepEvent| steps.push(to_agent_step(ev));
    let db_conn = match connect_once(db.parts.ssh.as_deref(), conn, workspace_id, secrets.as_conn(), &db.parts.home, 1, &mut emit).await {
        Ok(c) => c,
        Err(fail) => {
            steps.push(to_agent_step(fail.step_event()));
            return Ok(failed_result(steps));
        }
    };
    let (mut stream, mut state, forward) = match db_conn.raw {
        RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
        RawConn::MySql { .. } => return Err(refuse(REFUSE_MYSQL)),
    };
    let version = match pg::ping_raw(&mut stream, &secrets.password).await {
        Ok(v) => {
            steps.push(to_agent_step(StepEvent::ok(TestStep::Query)));
            v
        }
        Err(err) => {
            finish_conn(stream, false, forward).await;
            steps.push(to_agent_step(StepEvent::failed(err.step, err.code)));
            return Ok(failed_result(steps));
        }
    };
    if !state.is_trusted() {
        finish_conn(stream, false, forward).await;
        return Err(refuse(REFUSE_UNTRUSTED));
    }
    let role_note = match check_pg_role(&mut stream, &mut state, &conn.settings.env_label).await {
        Ok(note) => note,
        Err(err) => {
            finish_conn(stream, state.tx_status != b'I', forward).await;
            return Err(err);
        }
    };
    finish_conn(stream, state.tx_status != b'I', forward).await;
    // Strip hidden/format characters BEFORE masking so embedded bidi chars cannot split a secret.
    let stripped = strip_hidden(&version);
    let masked = mask_text(&stripped, mask);
    Ok(AgentTestResult { ok: true, steps, server_version: cut_utf8(&masked, MAX_VERSION_BYTES).to_owned(), role_note })
}

impl Database {
    /// Tests a saved connection as stored without opening a pool: reports step failures directly,
    /// cancels on save/delete/lock/caller cancel, never prompts, strips hidden chars before
    /// masking `server_version`, and runs the DBA-09 role check after connecting.
    pub async fn agent_test(
        self: &Arc<Self>,
        conn_id: &str,
        workspace_id: &str,
        limits: AgentLimits,
        mask: Option<AgentTextMask>,
        cancel: CancellationToken,
    ) -> Result<AgentTestResult, Error> {
        let _permit = Arc::clone(&self.agent_slots)
            .try_acquire_owned()
            .map_err(|_| Error::new(Code::Unavailable, "too many agent database calls are running"))?;
        self.require_unlocked()?;
        let epoch_cancel = self.pools.epoch_cancel();
        let deadline = Instant::now() + limits.timeout.saturating_add(limits.host_grace);
        let save_cancel = CancellationToken::new();
        let _guard = self.running_tests.register_for_conn(conn_id, save_cancel.clone());

        let work = async {
            let (conn, _) = self.load(conn_id, workspace_id).await?;
            if conn.engine != Engine::Postgres {
                return Err(refuse(REFUSE_MYSQL));
            }
            let password = match self.peek_secret(&conn, Slot::Password).await {
                Ok(Some(pw)) => pw,
                Ok(None) => zeroize::Zeroizing::new(Vec::new()),
                Err(err) if err.code() == Code::FailedPrecondition => return Err(refuse(REFUSE_CONN_CHANGED)),
                Err(err) => return Err(err),
            };
            let key_password = if conn.settings.ssl_key_path.is_empty() {
                zeroize::Zeroizing::new(Vec::new())
            } else {
                match self.peek_secret(&conn, Slot::KeyPassword).await {
                    Ok(Some(kp)) => kp,
                    Ok(None) => zeroize::Zeroizing::new(Vec::new()),
                    Err(err) if err.code() == Code::FailedPrecondition => return Err(refuse(REFUSE_CONN_CHANGED)),
                    Err(err) => return Err(err),
                }
            };
            let secrets = OwnedSecrets { password, key_password };
            run_test_on_conn(self, &conn, workspace_id, &secrets, mask.as_ref()).await
        };

        let wait_res = tokio::select! {
            res = tokio::time::timeout_at(deadline, work) => match res {
                Ok(inner) => inner,
                Err(_) => Err(Error::new(Code::DatabaseTimeout, "testing the database connection timed out")),
            },
            () = save_cancel.cancelled() => Err(refuse(REFUSE_CONN_CHANGED)),
            () = epoch_cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
            () = cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
        };
        match wait_res {
            Ok(res) => {
                refuse_if_cancelled(save_cancel.is_cancelled(), &epoch_cancel, &cancel)?;
                Ok(res)
            }
            Err(err) => {
                if err.message() == REFUSE_CONN_CHANGED && (epoch_cancel.is_cancelled() || cancel.is_cancelled()) {
                    return Err(refuse(REFUSE_LOCKED_OR_ENDED));
                }
                Err(err)
            }
        }
    }
}
