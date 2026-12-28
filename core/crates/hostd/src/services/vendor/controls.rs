//! The live controls of a running session: permission mode, model, effort, context usage, MCP
//! servers, queued messages and background tasks. What a mode widens is decided here, against the
//! adapter's allowlist, never by the client. A change runs beside the actor, right after the vault
//! was asked, and is recorded only once the vendor confirmed it. The port of
//! `vendor_session_controls.go`, `vendor_controls.go`, `vendor_mode.go` and `vendor_effort.go`.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_vendor_contract::{
    composer::{self, Listing},
    effort_switch_unsupported, invalid_effort, invalid_mode, session_closed, turn_not_running, Capability, ContextUsage, Controls,
    InterruptReceipt, McpAuth, McpServerStatus, EFFORT_LEVELS,
};
use fugue_vendorstore::Session as Record;

use super::failure::{self, public, safe, Failed};
use super::line::{Line, Place};
use super::live::{Change, Command, Live};
use super::models::WAIT;
use super::ops::{still_running, Done};
use super::start::CLAUDE;
use super::view::View;
use super::VendorSessions;
use crate::config::LogLevel;

const UNARY_LIMIT: Duration = Duration::from_secs(5);
const SWITCH_LIMIT: Duration = Duration::from_secs(30);
const INTERRUPT_LIMIT: Duration = Duration::from_secs(12);
const MCP_RECONNECT_LIMIT: Duration = Duration::from_secs(35);
const MCP_AUTH_LIMIT: Duration = Duration::from_secs(20);

fn unsupported() -> Failed {
    Failed::new(Code::VendorUnsupported, "the vendor does not support this operation")
}

/// One control of a running session that only the vendor answers.
pub(super) enum Action {
    McpReconnect(String),
    McpToggle(String, bool),
    McpAuthenticate(String),
    McpCallback(String, Secret<String>),
    StopTask(String),
    BackgroundTask(String),
}

impl Action {
    fn operation(&self) -> &'static str {
        match self {
            Self::McpReconnect(_) => "mcp_reconnect",
            Self::McpToggle(..) => "mcp_toggle",
            Self::McpAuthenticate(_) => "mcp_authenticate",
            Self::McpCallback(..) => "mcp_oauth_callback",
            Self::StopTask(_) => "stop_task",
            Self::BackgroundTask(_) => "background_task",
        }
    }

    /// What makes two calls of one command id the same. The callback URL carries an
    /// authorization code and is no part of it.
    fn subject(&self) -> [&str; 2] {
        match self {
            Self::McpReconnect(name) | Self::McpAuthenticate(name) | Self::McpCallback(name, _) => [name, ""],
            Self::McpToggle(name, enabled) => [name, if *enabled { "true" } else { "false" }],
            Self::StopTask(id) | Self::BackgroundTask(id) => [id, ""],
        }
    }

    fn limit(&self) -> Duration {
        match self {
            Self::McpReconnect(_) => MCP_RECONNECT_LIMIT,
            Self::McpAuthenticate(_) | Self::McpCallback(..) => MCP_AUTH_LIMIT,
            Self::McpToggle(..) | Self::StopTask(_) | Self::BackgroundTask(_) => UNARY_LIMIT,
        }
    }

    /// The line it waits in. A stop or a move of a task does not wait behind a change.
    fn line(&self) -> Option<Line> {
        match self {
            Self::StopTask(_) | Self::BackgroundTask(_) => None,
            _ => Some(Line::Servers),
        }
    }

    fn offered(&self) -> fn(&Capability) -> bool {
        match self {
            Self::StopTask(_) | Self::BackgroundTask(_) => |caps| caps.background_task_control,
            _ => |caps| caps.live_mcp_control,
        }
    }

    async fn run(self, controls: &dyn Controls) -> Result<Done, Error> {
        match self {
            Self::McpReconnect(name) => controls.mcp_reconnect(&name).await.map(|()| Done::Nothing),
            Self::McpToggle(name, enabled) => controls.mcp_toggle(&name, enabled).await.map(|()| Done::Nothing),
            Self::McpAuthenticate(name) => controls.mcp_authenticate(&name).await.map(Done::Auth),
            Self::McpCallback(name, url) => controls.mcp_submit_callback_url(&name, &url).await.map(|()| Done::Nothing),
            Self::StopTask(id) => controls.stop_task(&id).await.map(|()| Done::Nothing),
            Self::BackgroundTask(id) => controls.background_task(&id).await.map(Done::Flag),
        }
    }
}

impl VendorSessions {
    /// The record of a session whose vendor offers what is asked.
    pub(super) async fn capable(&self, session: &str, offered: fn(&Capability) -> bool) -> Result<Record, Failed> {
        let info = self.transcripts.records().snapshot(session).await.map_err(|err| public(&err))?;
        if info.vendor != CLAUDE || !offered(&self.adapter.capability()) {
            return Err(unsupported());
        }
        Ok(info)
    }

    /// The running session a control goes to, once its actor has taken everything asked before.
    pub(super) async fn controlled(&self, session: &str) -> Result<Arc<Live>, Failed> {
        // First, as the Go host: a locked vault is the answer, and nothing is listed for it.
        if !self.unlocked() {
            return Err(failure::vault_locked());
        }
        let live = self.live(session).ok_or_else(failure::not_live)?;
        live.call(Command::Admit).await.ok_or_else(failure::not_live)??;
        Ok(live)
    }

    /// The last checks before anything is sent to the vendor.
    pub(super) fn controls<'a>(&self, live: &'a Live) -> Result<&'a dyn Controls, Failed> {
        if !self.unlocked() {
            return Err(failure::vault_locked());
        }
        if live.close_requested().is_some() {
            return Err(public(&session_closed()));
        }
        live.session.controls().ok_or_else(unsupported)
    }

    /// Logs the code of a failed control, never what the vendor said.
    pub(super) fn control_failed(&self, operation: &str, session: &str, err: &Error) -> Failed {
        self.log(LogLevel::Warn, &format!("vendor control failed operation={operation} error_code={} session_id={session}", err.code()));
        if err.to_string() == session_closed().to_string() {
            public(err)
        } else {
            public(&safe(err))
        }
    }

    async fn record(&self, live: &Live, change: Change) -> Result<(), Failed> {
        live.call(|reply| Command::Record { change, reply }).await.ok_or_else(failure::not_live)?
    }

    pub(super) async fn set_mode_command(self: &Arc<Self>, command_id: &str, session: &str, mode: &str) -> Result<View, Failed> {
        let place = self.place(session, UNARY_LIMIT, Some(Line::Mode));
        self.capable(session, |_| true).await?;
        let caps = self.adapter.capability().mode;
        if mode.is_empty() || !caps.modes.iter().any(|allowed| allowed == mode) {
            return Err(public(&invalid_mode()));
        }
        if caps.switch.is_none() {
            return Err(Failed::new(Code::VendorModeUnsupported, "the vendor cannot change the permission mode of a running session"));
        }
        let (service, id, chosen) = (Arc::clone(self), session.to_owned(), mode.to_owned());
        let work = async move { service.set_mode(&id, &chosen, place).await.map(Done::view) };
        let done = self.commands.run(command_id, &["set_mode", session, mode], UNARY_LIMIT, work).await?;
        Done::into_view(done)
    }

    async fn set_mode(&self, session: &str, mode: &str, place: Place) -> Result<View, Failed> {
        let admitted = self.admitted(session, place).await?;
        let switched = self.sending(&admitted)?.set_permission_mode(mode).await;
        switched.map_err(|err| self.control_failed("set_mode", session, &err))?;
        self.record(&admitted.live, Change::Mode).await?;
        self.view(session).await
    }

    pub(super) async fn set_model_command(self: &Arc<Self>, command_id: &str, session: &str, model: &str) -> Result<View, Failed> {
        let place = self.place(session, SWITCH_LIMIT, Some(Line::Model));
        self.capable(session, |caps| caps.live_model_switch).await?;
        let (service, id, chosen) = (Arc::clone(self), session.to_owned(), model.to_owned());
        let work = async move { service.set_model(&id, chosen, place).await.map(Done::view) };
        let done = self.commands.run(command_id, &["set_model", session, model], SWITCH_LIMIT, work).await?;
        Done::into_view(done)
    }

    async fn set_model(&self, session: &str, model: String, place: Place) -> Result<View, Failed> {
        let admitted = self.admitted(session, place).await?;
        let switched = self.sending(&admitted)?.set_model(&model).await;
        switched.map_err(|err| self.control_failed("set_model", session, &err))?;
        // Before the event of the change, which is what makes a client read the note again.
        self.activity.set_effort_note(session, "", String::new());
        self.record(&admitted.live, Change::Model(model.clone())).await?;
        // Part of the switch that was made: no limit keeps it back.
        self.reset_effort_for(&admitted.live, session, &model).await;
        self.view(session).await
    }

    /// Goes back to the default effort when `model` does not offer the recorded level. The model
    /// switch has happened, so a failed reset is only logged.
    async fn reset_effort_for(&self, live: &Live, session: &str, model: &str) {
        let Ok(info) = self.transcripts.records().snapshot(session).await else { return };
        if info.effort.is_empty() || self.adapter.capability().effort_switch.is_none() {
            return;
        }
        let listing = self.listing_for(&info.account_id, WAIT).await;
        let offered = self.offered_efforts(listing.as_deref(), model);
        let note = composer::effort_reset_note(&info.effort, model, &offered);
        if note.is_empty() {
            return;
        }
        let reset = match self.controls(live) {
            Ok(controls) => controls.set_effort("").await.map_err(|err| self.control_failed("reset_effort", session, &err)),
            Err(refused) => Err(refused),
        };
        let recorded = match reset {
            Ok(level) => self.record(live, Change::Effort { level, note }).await,
            Err(refused) => Err(refused),
        };
        if let Err(refused) = recorded {
            self.activity.set_effort_note(session, "", String::new());
            let line = format!("resetting the effort after a model change failed code={} session_id={session}", refused.code);
            self.log(LogLevel::Warn, &line);
        }
    }

    /// The levels `model` offers, as far as the vendor's `listing` says.
    fn offered_efforts(&self, listing: Option<&Listing>, model: &str) -> Vec<String> {
        let caps = self.adapter.capability();
        let base = composer::capability_efforts(caps.effort, &caps.effort_levels);
        composer::efforts_for_model(&base, listing, model)
    }

    pub(super) async fn set_effort_command(self: &Arc<Self>, command_id: &str, session: &str, effort: &str) -> Result<View, Failed> {
        let place = self.place(session, SWITCH_LIMIT, Some(Line::Model));
        if !effort.is_empty() && !EFFORT_LEVELS.contains(&effort) {
            return Err(public(&invalid_effort()));
        }
        self.capable(session, |_| true).await?;
        if self.adapter.capability().effort_switch.is_none() {
            return Err(public(&effort_switch_unsupported()));
        }
        let (service, id, chosen) = (Arc::clone(self), session.to_owned(), effort.to_owned());
        let work = async move { service.set_effort(&id, &chosen, place).await.map(Done::view) };
        let done = self.commands.run(command_id, &["set_effort", session, effort], SWITCH_LIMIT, work).await?;
        Done::into_view(done)
    }

    async fn set_effort(&self, session: &str, effort: &str, place: Place) -> Result<View, Failed> {
        // Before the turn in line is taken up, since a listing may have to be made. Nothing is
        // listed for a locked vault or for no session.
        let listing = match !effort.is_empty() && place.is_live() && self.unlocked() {
            true => match self.transcripts.records().snapshot(session).await {
                Ok(info) => self.listing_for(&info.account_id, WAIT).await,
                // The turn in line refuses it.
                Err(_) => None,
            },
            false => None,
        };
        let admitted = self.admitted(session, place).await?;
        if !effort.is_empty() {
            // The model is read in turn: a switch asked before this one may have changed it.
            let info = self.transcripts.records().snapshot(session).await.map_err(|err| public(&err))?;
            if !self.offered_efforts(listing.as_deref(), &info.model).iter().any(|offered| offered == effort) {
                return Err(public(&invalid_effort()));
            }
        }
        let applied = self.sending(&admitted)?.set_effort(effort).await;
        let applied = applied.map_err(|err| self.control_failed("set_effort", session, &err))?;
        self.record(&admitted.live, Change::Effort { level: applied, note: String::new() }).await?;
        self.view(session).await
    }

    /// Runs a reading on its own task, so that a caller that goes away cuts no request to the
    /// vendor in half, and waits for it no longer than the unary limit.
    async fn reading<T, F>(self: &Arc<Self>, session: &str, operation: &'static str, ask: F) -> Result<T, Failed>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a dyn Controls) -> futures::future::BoxFuture<'a, Result<T, Error>> + Send + 'static,
    {
        let (service, id) = (Arc::clone(self), session.to_owned());
        let work = tokio::spawn(async move {
            let live = service.controlled(&id).await?;
            let answered = ask(service.controls(&live)?).await;
            answered.map_err(|err| service.control_failed(operation, &id, &err))
        });
        within(UNARY_LIMIT, async {
            work.await.unwrap_or_else(|_| Err(Failed::new(Code::Internal, "the vendor session operation failed")))
        })
        .await
    }

    pub(super) async fn context_usage(self: &Arc<Self>, session: &str) -> Result<ContextUsage, Failed> {
        self.capable(session, |caps| caps.context_usage).await?;
        self.reading(session, "context_usage", |controls| controls.context_usage()).await
    }

    pub(super) async fn mcp_status(self: &Arc<Self>, session: &str) -> Result<Vec<McpServerStatus>, Failed> {
        self.capable(session, |caps| caps.live_mcp_control).await?;
        self.reading(session, "mcp_status", |controls| controls.mcp_status()).await
    }

    async fn act(self: &Arc<Self>, command_id: &str, session: &str, action: Action) -> Result<Done, Failed> {
        let place = self.place(session, action.limit(), action.line());
        self.capable(session, action.offered()).await?;
        let (operation, limit) = (action.operation(), action.limit());
        let [subject, more] = action.subject().map(str::to_owned);
        let (service, id) = (Arc::clone(self), session.to_owned());
        let work = async move {
            let admitted = service.admitted(&id, place).await?;
            let done = action.run(service.sending(&admitted)?).await;
            done.map_err(|err| service.control_failed(operation, &id, &err))
        };
        let canonical = [operation, session, &subject, &more];
        self.commands.run(command_id, &canonical, limit, work).await?.ok_or_else(still_running)
    }

    pub(super) async fn action_command(self: &Arc<Self>, command_id: &str, session: &str, action: Action) -> Result<(), Failed> {
        self.act(command_id, session, action).await.map(drop)
    }

    pub(super) async fn authenticate_command(self: &Arc<Self>, command_id: &str, session: &str, name: String) -> Result<McpAuth, Failed> {
        match self.act(command_id, session, Action::McpAuthenticate(name)).await? {
            Done::Auth(auth) => Ok(auth),
            _ => Err(still_running()),
        }
    }

    pub(super) async fn background_command(self: &Arc<Self>, command_id: &str, session: &str, tool_use: String) -> Result<bool, Failed> {
        match self.act(command_id, session, Action::BackgroundTask(tool_use)).await? {
            Done::Flag(background) => Ok(background),
            _ => Err(still_running()),
        }
    }

    /// Stops the running turn and withdraws what the vendor queued behind it. Like an
    /// interrupt it does not wait for the actor.
    pub(super) async fn cancel_queued_command(self: &Arc<Self>, command_id: &str, session: &str) -> Result<InterruptReceipt, Failed> {
        self.capable(session, |caps| caps.background_task_control).await?;
        let (service, id) = (Arc::clone(self), session.to_owned());
        let work = async move {
            let live = service.live(&id).ok_or_else(failure::not_live)?;
            let controls = service.controls(&live)?;
            // A message the vendor does not have yet is kept back, and nothing is queued.
            let Some(turn) = live.withdraw(service.relay.as_ref())? else { return Ok(Done::Receipt(InterruptReceipt::default())) };
            let receipt = controls.cancel_queued(&fugue_vendor_contract::TurnRef { id: turn.clone() }).await;
            receipt.map(Done::Receipt).map_err(|err| {
                // Only a refusal made before anything was written takes the mark back: after a
                // timeout the interrupt may have reached the vendor, and the turn be stopping.
                if err.to_string() == turn_not_running().to_string() {
                    live.not_withdrawn(&turn);
                }
                service.control_failed("cancel_queued", &id, &err)
            })
        };
        match self.commands.run(command_id, &["cancel_queued", session], INTERRUPT_LIMIT, work).await? {
            Some(Done::Receipt(receipt)) => Ok(receipt),
            _ => Err(still_running()),
        }
    }
}

async fn within<T>(limit: Duration, work: impl Future<Output = Result<T, Failed>>) -> Result<T, Failed> {
    let late = |_| Err(Failed::new(Code::DeadlineExceeded, "the vendor session operation failed"));
    tokio::time::timeout(limit, work).await.unwrap_or_else(late)
}
