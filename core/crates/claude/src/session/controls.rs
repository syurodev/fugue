//! The live controls of a session: permission mode, model, effort, context usage, MCP servers,
//! queued messages and background tasks. A value off the allowlist is never sent, a change counts
//! only on the CLI's success answer, and the CLI's error text never leaves.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_vendor_contract::{
    effort_switch_unsupported, invalid_effort, invalid_mode, turn_not_running, Admit, ContextUsage, Controls, InterruptReceipt, McpAuth,
    McpServerStatus, SendNow, TurnRef, EFFORT_LEVELS,
};
use futures::future::BoxFuture;
use tokio::time::Instant;

use super::shared::{detached, lock, Answer, Phase, Shared, CONTROL_TIMEOUT};
use super::start::ClaudeSession;
use crate::{
    applied_effort, context_usage, interrupt_receipt, mcp_auth, mcp_status, message_cancelled, send_now_answer, task_backgrounded,
    validate_callback_url, validate_control_id, validate_effort, validate_mcp_name, validate_mode, validate_model, ControlRequest,
    EFFORT_ID_PREFIX, INTERRUPT_ID_PREFIX, MCP_ID_PREFIX, MODEL_ID_PREFIX, MODE_ID_PREFIX, SEND_NOW_ID_PREFIX, TASK_ID_PREFIX,
    USAGE_ID_PREFIX,
};

const MCP_RECONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const MCP_AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(10);

/// What a mode switch achieved: the mode the CLI reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeResult {
    pub mode: String,
}

fn payload(answer: &Answer) -> &str {
    answer.payload.as_ref().map_or("", |p| p.reveal().as_str())
}

async fn effort_request(shared: &Arc<Shared>, request: &ControlRequest<'_>) -> Result<Answer, Error> {
    // A CLI that does not know the request refuses it.
    let answer = shared.request(EFFORT_ID_PREFIX, request, CONTROL_TIMEOUT, "effort change").await;
    answer.map_err(|error| if error.code() == Code::FailedPrecondition { effort_switch_unsupported() } else { error })
}

async fn read_effort(shared: &Arc<Shared>) -> Result<String, Error> {
    let answer = effort_request(shared, &ControlRequest::GetSettings).await?;
    applied_effort(payload(&answer), shared.redactor.as_ref()).ok_or_else(effort_switch_unsupported)
}

async fn apply_effort(shared: &Arc<Shared>, effort: &str) -> Result<(), Error> {
    let level = (!effort.is_empty()).then_some(effort);
    effort_request(shared, &ControlRequest::ApplyFlagSettings(level)).await.map(drop)
}

/// Sends the recorded level again, best effort: the caller gets the first error.
async fn restore_effort(shared: &Arc<Shared>) {
    let effort = shared.state().effort.clone();
    let _ = apply_effort(shared, &effort).await;
}

/// The CLI answers success even when the level does not change, so only the level read back counts.
async fn set_effort(shared: Arc<Shared>, effort: String) -> Result<String, Error> {
    let _one = shared.effort.lock().await;
    let before = read_effort(&shared).await?;
    if let Err(error) = apply_effort(&shared, &effort).await {
        restore_effort(&shared).await;
        return Err(error);
    }
    let after = match read_effort(&shared).await {
        Ok(after) => after,
        Err(error) => {
            restore_effort(&shared).await;
            return Err(error);
        }
    };
    let recorded = if effort.is_empty() || after == effort {
        effort
    } else if after != before && EFFORT_LEVELS.contains(&after.as_str()) {
        // The CLI capped the level to what the model takes.
        after
    } else {
        restore_effort(&shared).await;
        return Err(effort_switch_unsupported());
    };
    shared.state().effort.clone_from(&recorded);
    Ok(recorded)
}

impl ClaudeSession {
    /// The mode the CLI last reported as in effect.
    pub fn permission_mode(&self) -> String {
        self.shared.state().mode.clone()
    }

    /// Switches the permission mode through the CLI's own control request, never a flag.
    pub async fn set_permission_mode(&self, mode: &str) -> Result<ModeResult, Error> {
        if mode.is_empty() {
            return Err(invalid_mode());
        }
        validate_mode(mode)?;
        let request = ControlRequest::SetPermissionMode { mode };
        let reports = self.shared.state().mode_reports;
        let answer = self.shared.request(MODE_ID_PREFIX, &request, CONTROL_TIMEOUT, "permission mode change").await?;
        // A mode the answer names is in place already, put there by the reader in the order of
        // the CLI's output: writing it again here could go over a later report.
        let applied = if answer.mode.is_empty() {
            let mut state = self.shared.state();
            state.infer_mode(mode, reports);
            state.mode.clone()
        } else {
            answer.mode
        };
        Ok(ModeResult { mode: applied })
    }

    /// Switches the model; the empty one resets to the account default.
    pub async fn set_model(&self, model: &str) -> Result<(), Error> {
        validate_model(model)?;
        let request = ControlRequest::SetModel { model };
        self.shared.request(MODEL_ID_PREFIX, &request, CONTROL_TIMEOUT, "model change").await.map(drop)
    }

    /// Changes the reasoning effort and returns the level to record, empty for the default.
    pub async fn set_effort(&self, effort: &str) -> Result<String, Error> {
        validate_effort(effort).map_err(|_| invalid_effort())?;
        detached(set_effort(Arc::clone(&self.shared), effort.to_owned())).await
    }

    /// The `/context` breakdown.
    pub async fn context_usage(&self) -> Result<ContextUsage, Error> {
        let answer =
            self.shared.request(USAGE_ID_PREFIX, &ControlRequest::GetContextUsage, CONTROL_TIMEOUT, "context usage request").await?;
        context_usage(payload(&answer), self.shared.redactor.as_ref())
            .ok_or_else(|| Error::new(Code::FailedPrecondition, "claude returned no context usage"))
    }

    async fn mcp(&self, request: &ControlRequest<'_>, timeout: Duration, what: &'static str) -> Result<Answer, Error> {
        self.shared.request(MCP_ID_PREFIX, request, timeout, what).await
    }

    /// The MCP servers of the running session.
    pub async fn mcp_status(&self) -> Result<Vec<McpServerStatus>, Error> {
        let answer = self.mcp(&ControlRequest::McpStatus, CONTROL_TIMEOUT, "mcp status request").await?;
        mcp_status(payload(&answer), self.shared.redactor.as_ref())
            .ok_or_else(|| Error::new(Code::FailedPrecondition, "claude returned no mcp status"))
    }

    pub async fn mcp_reconnect(&self, name: &str) -> Result<(), Error> {
        validate_mcp_name(name)?;
        self.mcp(&ControlRequest::McpReconnect { name }, MCP_RECONNECT_TIMEOUT, "mcp reconnect request").await.map(drop)
    }

    pub async fn mcp_toggle(&self, name: &str, enabled: bool) -> Result<(), Error> {
        validate_mcp_name(name)?;
        self.mcp(&ControlRequest::McpToggle { name, enabled }, CONTROL_TIMEOUT, "mcp toggle request").await.map(drop)
    }

    /// Starts the OAuth login of a server. The URL is untrusted and only travels in the result.
    pub async fn mcp_authenticate(&self, name: &str) -> Result<McpAuth, Error> {
        validate_mcp_name(name)?;
        let answer = self.mcp(&ControlRequest::McpAuthenticate { name }, MCP_AUTH_TIMEOUT, "mcp authentication request").await?;
        Ok(mcp_auth(payload(&answer)))
    }

    /// Hands the CLI the pasted callback URL, which carries the authorization code.
    pub async fn mcp_submit_callback_url(&self, name: &str, callback_url: &Secret<String>) -> Result<(), Error> {
        validate_mcp_name(name)?;
        validate_callback_url(callback_url.reveal())?;
        let request = ControlRequest::McpOauthCallbackUrl { name, callback_url: callback_url.reveal() };
        self.mcp(&request, MCP_AUTH_TIMEOUT, "mcp callback request").await.map(drop)
    }

    /// Interrupts the running turn and cancels every queued message. A turn that does not end is an
    /// error here; unlike an interrupt it does not stop the session.
    pub async fn interrupt_cancel_queued(&self, turn: &TurnRef) -> Result<InterruptReceipt, Error> {
        let done = self.shared.running(turn)?;
        // A fresh suffix: two calls for one turn each wait for their own answer.
        let id = format!("{INTERRUPT_ID_PREFIX}{}-{}", turn.id, self.shared.new_id()?);
        let request = ControlRequest::stop(true);
        // A Stop as any other: noted under the write lock, so nothing is asked or steered after it.
        let stopping = turn.clone();
        let admit = move |shared: &Shared| {
            shared.running(&stopping)?;
            shared.note_stop(&stopping.id);
            Ok(())
        };
        let answer = self.shared.ask_if(id, &request, INTERRUPT_TIMEOUT, "queued interrupt", admit).await?;
        if answer.response.subtype != "success" {
            return Err(Error::new(Code::FailedPrecondition, "claude refused the queued interrupt"));
        }
        let receipt = interrupt_receipt(payload(&answer));
        tokio::select! {
            biased;
            () = done.cancelled() => Ok(receipt),
            () = tokio::time::sleep(INTERRUPT_TIMEOUT) => {
                Err(Error::new(Code::DeadlineExceeded, "claude did not end the turn after the queued interrupt"))
            }
        }
    }

    /// Whether this process listed the capability, so that the request is not read as a stop. A process that has
    /// ended offers nothing.
    pub fn offers_send_now(&self) -> bool {
        let state = self.shared.state();
        state.send_now && state.phase != Phase::Closed
    }

    /// Asks the CLI to take the waiting message `uuid` now. Nothing is written to a CLI that did not offer it, nor
    /// when `admit`, asked under the write lock, no longer wants it.
    pub async fn send_now(&self, turn: &TurnRef, uuid: &str, admit: Admit) -> Result<SendNow, Error> {
        validate_control_id(uuid)?;
        self.shared.running(turn)?;
        if !self.offers_send_now() {
            return Err(Error::new(Code::VendorUnsupported, "claude does not offer to take a waiting message now"));
        }
        let id = format!("{SEND_NOW_ID_PREFIX}{}", self.shared.new_id()?);
        let request = ControlRequest::Interrupt { cancel_queued: false, send_now: true, message_uuid: Some(uuid) };
        // Looked at again under the write lock: a Stop, another turn or a long wait for the writer writes nothing.
        let (turn, deadline) = (turn.clone(), Instant::now() + CONTROL_TIMEOUT);
        let written = Arc::new(AtomicBool::new(false));
        let writing = Arc::clone(&written);
        let admit = move |shared: &Shared| {
            shared.running(&turn)?;
            if Instant::now() >= deadline || lock(&shared.normalizer).stop_asked(&turn.id) || !admit() {
                return Err(turn_not_running());
            }
            writing.store(true, Ordering::Release);
            Ok(())
        };
        let answer = match self.shared.ask_if(id, &request, CONTROL_TIMEOUT, "send now request", admit).await {
            Ok(answer) => answer,
            // No answer says nothing of the message: it still waits, and the CLI takes it in its time. A request
            // the writer never got to is not one without an answer.
            Err(error) if error.code() == Code::DeadlineExceeded => {
                return if written.load(Ordering::Acquire) { Ok(SendNow::Delivering) } else { Err(turn_not_running()) };
            }
            Err(error) => return Err(error),
        };
        if answer.response.subtype != "success" {
            return Err(Error::new(Code::FailedPrecondition, "claude refused the send now request"));
        }
        Ok(send_now_answer(payload(&answer)))
    }

    async fn task(&self, request: &ControlRequest<'_>, what: &'static str) -> Result<Answer, Error> {
        self.shared.request(TASK_ID_PREFIX, request, CONTROL_TIMEOUT, what).await
    }

    /// Withdraws a queued message; `false` means the CLI kept it.
    pub async fn cancel_async_message(&self, uuid: &str) -> Result<bool, Error> {
        validate_control_id(uuid)?;
        let answer = self.task(&ControlRequest::CancelAsyncMessage { uuid }, "message cancellation request").await?;
        Ok(message_cancelled(payload(&answer)))
    }

    pub async fn stop_task(&self, task_id: &str) -> Result<(), Error> {
        validate_control_id(task_id)?;
        self.task(&ControlRequest::StopTask { task_id }, "task stop request").await.map(drop)
    }

    /// Detaches the blocking task of a tool call; `true` when the CLI did.
    pub async fn background_task(&self, tool_use_id: &str) -> Result<bool, Error> {
        validate_control_id(tool_use_id)?;
        let answer = self.task(&ControlRequest::BackgroundTasks { tool_use_id }, "background task request").await?;
        Ok(task_backgrounded(payload(&answer)))
    }
}

/// The port's view of the same controls.
impl Controls for ClaudeSession {
    fn set_permission_mode<'a>(&'a self, mode: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { ClaudeSession::set_permission_mode(self, mode).await.map(drop) })
    }

    fn set_model<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ClaudeSession::set_model(self, model))
    }

    fn set_effort<'a>(&'a self, effort: &'a str) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(ClaudeSession::set_effort(self, effort))
    }

    fn context_usage(&self) -> BoxFuture<'_, Result<ContextUsage, Error>> {
        Box::pin(ClaudeSession::context_usage(self))
    }

    fn mcp_status(&self) -> BoxFuture<'_, Result<Vec<McpServerStatus>, Error>> {
        Box::pin(ClaudeSession::mcp_status(self))
    }

    fn mcp_reconnect<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ClaudeSession::mcp_reconnect(self, name))
    }

    fn mcp_toggle<'a>(&'a self, name: &'a str, enabled: bool) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ClaudeSession::mcp_toggle(self, name, enabled))
    }

    fn mcp_authenticate<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<McpAuth, Error>> {
        Box::pin(ClaudeSession::mcp_authenticate(self, name))
    }

    fn mcp_submit_callback_url<'a>(&'a self, name: &'a str, callback_url: &'a Secret<String>) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ClaudeSession::mcp_submit_callback_url(self, name, callback_url))
    }

    fn stop_task<'a>(&'a self, task_id: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ClaudeSession::stop_task(self, task_id))
    }

    fn background_task<'a>(&'a self, tool_use_id: &'a str) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(ClaudeSession::background_task(self, tool_use_id))
    }

    fn cancel_queued<'a>(&'a self, turn: &'a TurnRef) -> BoxFuture<'a, Result<InterruptReceipt, Error>> {
        Box::pin(ClaudeSession::interrupt_cancel_queued(self, turn))
    }

    fn offers_send_now(&self) -> bool {
        ClaudeSession::offers_send_now(self)
    }

    fn send_now<'a>(&'a self, turn: &'a TurnRef, token: &'a str, admit: Admit) -> BoxFuture<'a, Result<SendNow, Error>> {
        Box::pin(ClaudeSession::send_now(self, turn, token, admit))
    }
}
