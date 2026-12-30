//! The calls of the Host API: each state-changing one runs once per `command_id`, detached from
//! the caller, and a stop never waits behind a send. The port of `vendor_service.go`.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{
    check_attachments, check_references, inline_text, native_attachments, reference_text, require_native, validate_input, Attachment,
    CloseReason, FileReference, Input, InputOrigin, InterruptReceipt, McpAuth,
};
use fugue_vendorstore::Session as Record;
use tokio::time::Instant;

use super::closing::Resuming;
use super::command::{digest, hex, sha256, ANSWER_LIMIT};
use super::deliver::Claim;
use super::failure::{self, public, safe, Failed};
use super::live::Command;
use super::lost::lost_runs;
use super::recover::Recorded;
use super::sent::Sent;
use super::start::{stopped, Profile, CLAUDE, SPAWN_LIMIT};
use super::view::View;
use super::VendorSessions;
use crate::config::LogLevel;

const CLOSE_LIMIT: Duration = Duration::from_secs(30);
const INTERRUPT_LIMIT: Duration = Duration::from_secs(12);
/// What Send does before the actor takes the message: a resume and the wait for the actor.
pub(super) const INPUT_LIMIT: Duration = SPAWN_LIMIT.saturating_add(ANSWER_LIMIT);
const HOST_COMMANDS: [&str; 3] = ["/fugue:team", "/fugue:solo", "/fugue:account"];
pub(super) const RESUMABLE_BY_SEND: &str = "the vendor session is stopped; resume it to continue";

pub(super) fn still_running() -> Failed {
    Failed::new(Code::DeadlineExceeded, "the vendor operation is still running; retry with the same command_id")
}

/// The `/fugue:` namespace is the host's: it never reaches a vendor.
fn refuse_host_command(text: &str) -> Result<(), Failed> {
    let command = text.trim_start();
    if !command.starts_with("/fugue:") {
        return Ok(());
    }
    if HOST_COMMANDS.contains(&command) {
        return Err(Failed::new(Code::VendorCommandUnavailable, "the /fugue: command is not available yet"));
    }
    Err(Failed::new(Code::VendorUnknownCommand, "the /fugue: command is not available"))
}

/// One message as a client gave it.
pub(super) struct Message {
    pub(super) session_id: String,
    pub(super) text: String,
    pub(super) attachments: Vec<Attachment>,
    /// Files and folders that go by their path.
    pub(super) files: Vec<FileReference>,
}

/// What a finished command answers its retries with.
#[derive(Clone)]
pub(super) enum Done {
    Nothing,
    View(Box<View>),
    Flag(bool),
    Receipt(InterruptReceipt),
    Auth(McpAuth),
    /// The count of dropped prompts and the line for the user.
    Cancelled(i32, &'static str),
}

/// What a start or resume request names.
pub(super) struct Target {
    pub(super) workspace_id: String,
    pub(super) root_name: String,
    pub(super) profile: Profile,
}

impl Done {
    pub(super) fn view(view: View) -> Self {
        Self::View(Box::new(view))
    }

    /// The view a command ended with; `None` means it still runs.
    pub(super) fn into_view(done: Option<Self>) -> Result<View, Failed> {
        match done {
            Some(Self::View(view)) => Ok(*view),
            _ => Err(still_running()),
        }
    }
}

/// A message checked and made ready, with the durable name and the meaning of its command.
pub(super) struct Prepared {
    pub(super) session_id: String,
    pub(super) input: Input,
    /// What the transcript keeps of it.
    pub(super) sent: Sent,
    pub(super) claim: Claim,
    pub(super) canonical: Vec<String>,
}

/// The rules of every message, by `send` and by `steer`.
pub(super) fn prepare(operation: &str, command_id: &str, message: Message) -> Result<Prepared, Failed> {
    let Message { session_id, text, attachments, files } = message;
    refuse_host_command(&text)?;
    check_attachments(&attachments).map_err(|err| Failed::keep(&err))?;
    check_references(&files).map_err(|err| Failed::keep(&err))?;
    let mut sent_text = format!("{text}{}{}", inline_text(&attachments), reference_text(&files));
    if text.is_empty() {
        sent_text = sent_text.trim_start().to_owned();
    }
    let input = Input { text: sent_text, origin: InputOrigin::User, attachments: native_attachments(&attachments) };
    let mut canonical = vec![operation.to_owned(), session_id.clone(), text.clone()];
    for file in &attachments {
        let data = hex(&sha256(file.data.as_slice()));
        canonical.extend([file.name.clone(), file.media_type.clone(), data]);
    }
    // Added only when there are some, so that a message without them keeps the digest it had.
    for file in &files {
        let kind = if file.folder { "folder" } else { "file" };
        canonical.extend(["reference".to_owned(), kind.to_owned(), file.name.clone(), file.path.clone(), file.size.to_string()]);
    }
    let meaning: Vec<&str> = canonical.iter().map(String::as_str).collect();
    let claim = Claim::new(command_id, digest(&meaning));
    Ok(Prepared { session_id, input, sent: Sent::new(text, attachments, files), claim, canonical })
}

impl VendorSessions {
    /// Refuses, before a command is claimed, what the adapter would refuse before it writes.
    pub(super) fn check_input(&self, input: &Input) -> Result<(), Failed> {
        validate_input(input).map_err(|err| public(&err))?;
        require_native(&input.attachments, &self.adapter.capability()).map_err(|err| public(&err))
    }

    pub(super) fn refused(&self, operation: &str, ids: &str, failed: &Failed) {
        let line = format!("vendor rpc refused operation={operation} error_code={}{ids}", failed.code);
        self.log(LogLevel::Warn, &line);
    }

    pub(super) async fn start_command(self: &Arc<Self>, command_id: &str, vendor: &str, target: Target) -> Result<View, Failed> {
        if vendor != CLAUDE {
            return Err(Failed::new(Code::VendorUnsupported, "the vendor is not supported yet"));
        }
        let Target { workspace_id, root_name, profile } = target;
        profile.validate()?;
        let canonical = [
            "start",
            vendor,
            &workspace_id,
            &root_name,
            &profile.model,
            &profile.effort,
            &profile.resume_session_id,
            &profile.permission_mode,
        ];
        let service = Arc::clone(self);
        let (workspace, root, chosen) = (workspace_id.clone(), root_name.clone(), profile.clone());
        let work = async move { service.start(&workspace, &root, chosen).await.map(Done::view) };
        let done = self.commands.run(command_id, &canonical, SPAWN_LIMIT, work).await?;
        Done::into_view(done)
    }

    pub(super) async fn resume_command(self: &Arc<Self>, command_id: &str, session: &str, target: Target) -> Result<View, Failed> {
        let Target { workspace_id, root_name, profile } = target;
        if !profile.resume_session_id.is_empty() {
            return Err(Failed::new(Code::VendorInvalidProfile, "resume uses the session's stored handle"));
        }
        profile.validate()?;
        let canonical = ["resume", session, &workspace_id, &root_name, &profile.model, &profile.effort, &profile.permission_mode];
        let service = Arc::clone(self);
        let (id, workspace, root, mode) = (session.to_owned(), workspace_id.clone(), root_name.clone(), profile.permission_mode.clone());
        // Before the record is read, and before the command runs: a close from here on is seen.
        let resuming = self.resuming(session);
        let work = async move {
            let info = service.bound(&id, &workspace, &root).await?;
            service.resume(info, mode, true, resuming).await?;
            service.view(&id).await.map(Done::view)
        };
        let done = self.commands.run(command_id, &canonical, SPAWN_LIMIT, work).await?;
        Done::into_view(done)
    }

    pub(super) async fn send_command(self: &Arc<Self>, command_id: &str, message: Message) -> Result<(), Failed> {
        self.send_as(command_id, message, false).await
    }

    /// The send path for both: `compaction` marks the context panel's Compact (`compaction.rs`).
    pub(super) async fn send_as(self: &Arc<Self>, command_id: &str, message: Message, compaction: bool) -> Result<(), Failed> {
        let Prepared { session_id, input, sent, claim, mut canonical } = prepare("send", command_id, message)?;
        if compaction {
            canonical.push("compaction".to_owned());
        }
        let canonical: Vec<&str> = canonical.iter().map(String::as_str).collect();
        let (service, id) = (Arc::clone(self), session_id);
        let work = async move { service.deliver(&id, input, sent, claim, compaction).await.map(|()| Done::Nothing) };
        let done = self.commands.run(command_id, &canonical, INPUT_LIMIT, work).await?;
        done.map(drop).ok_or_else(still_running)
    }

    /// One delivery: the durable claim first, a resume if the session is stopped, then the actor.
    async fn deliver(
        self: &Arc<Self>,
        session: &str,
        mut input: Input,
        mut sent: Sent,
        claim: Claim,
        compaction: bool,
    ) -> Result<(), Failed> {
        if !self.unlocked() {
            return Err(failure::vault_locked());
        }
        let records = self.transcripts.records();
        // Before the claim is read: a close from here on is seen, also one of a run that is live
        // now and gone when the claim is read.
        let resuming = self.resuming(session);
        // Also after the memory of the command is gone, and after a restart.
        if claim.delivered(records, session).await? {
            return Ok(());
        }
        // Held until the actor answers, so that a Stop finds the message all the way there.
        let _preparing = self.fit_input(session, &mut input, &mut sent).await?;
        let started = Instant::now();
        // A Compact is for the session the user saw live: it starts no stopped one.
        if compaction {
            self.still_compactable(session).await?;
        } else {
            self.resume_for_send(session, resuming).await?;
        }
        self.account_still_served(session).await?;
        let resumed = started.elapsed();
        self.check_input(&input)?;
        let outcome = match self.live(session) {
            Some(live) => {
                let asked = claim.clone();
                match live.call(|reply| Command::Send { input, sent, claim, compaction, reply }).await {
                    Some(sent) => sent,
                    // The actor ended without an answer, also in the middle of the delivery: the
                    // claim says whether the vendor may have the message.
                    None => asked.delivered(records, session).await.and_then(|known| if known { Ok(()) } else { Err(failure::not_live()) }),
                }
            }
            None => Err(failure::not_live()),
        };
        let elapsed = started.elapsed();
        if elapsed >= ANSWER_LIMIT {
            let line = format!("vendor delivery was slow session_id={session} elapsed_ms={}", elapsed.as_millis());
            self.log(LogLevel::Warn, &format!("{line} resume_ms={} delivered={}", resumed.as_millis(), outcome.is_ok()));
        }
        match outcome {
            Err(failed) if failed.code == Code::VendorSessionNotFound => match records.snapshot(session).await {
                Ok(info) if stopped(&info.state) => Err(Failed::new(Code::VendorSessionState, RESUMABLE_BY_SEND)),
                _ => Err(failed),
            },
            outcome => outcome,
        }
    }

    /// A message to a stopped session starts it again, when nothing is in doubt about it.
    async fn resume_for_send(self: &Arc<Self>, session: &str, resuming: Resuming) -> Result<(), Failed> {
        // A live session is not resumed: no note stays behind for it.
        if self.live(session).is_some() {
            return Ok(());
        }
        // A session that cannot be read is left to the delivery, which refuses it.
        let Ok(info) = self.transcripts.records().snapshot(session).await else { return Ok(()) };
        if !stopped(&info.state) {
            return Ok(());
        }
        // A team session is its team's to start again.
        if info.role == "team_manager" || info.role == "member" {
            return Err(Failed::new(Code::VendorSessionState, RESUMABLE_BY_SEND));
        }
        self.resume(info, String::new(), false, resuming).await
    }

    /// Stops the running turn at once; `false` when the stop is still on its way.
    pub(super) async fn interrupt_command(self: &Arc<Self>, command_id: &str, session: &str) -> Result<bool, Failed> {
        let (service, id) = (Arc::clone(self), session.to_owned());
        let work = async move {
            // A message being scaled down has no turn yet; a Stop keeps it back.
            let preparing = service.preparing.stop(&id);
            let stopped = match service.live(&id) {
                Some(live) => live.interrupt(service.relay.as_ref()),
                None => Err(failure::not_live()),
            };
            stopped.or_else(|failed| if preparing { Ok(()) } else { Err(failed) }).map(|()| Done::Nothing)
        };
        let done = self.commands.run(command_id, &["interrupt", session], INTERRUPT_LIMIT, work).await?;
        Ok(done.is_some())
    }

    pub(super) async fn close_command(self: &Arc<Self>, command_id: &str, session: &str) -> Result<bool, Failed> {
        let (service, id) = (Arc::clone(self), session.to_owned());
        let work = async move { service.close_session(&id).await.map(|()| Done::Nothing) };
        let done = self.commands.run(command_id, &["close", session], CLOSE_LIMIT, work).await?;
        Ok(done.is_some())
    }

    async fn close_session(&self, session: &str) -> Result<(), Failed> {
        // A resume under way has no actor to ask: it is told here, and its token ends at once.
        self.note_close(session);
        self.tokens.revoke_session(session);
        // A message being scaled down goes with it.
        self.preparing.stop(session);
        if let Some(live) = self.live(session) {
            live.request_close(CloseReason::UserRequest);
            live.wait().await;
            // A failure recorded before the close was asked for may have left it detached.
            return match self.transcripts.records().snapshot(session).await {
                Ok(info) if info.state == "detached" => self.close_stopped(info).await,
                _ => Ok(()),
            };
        }
        // As the Go host: of an unreadable session only the code is told.
        let info = self.transcripts.records().snapshot(session).await.map_err(|err| public(&safe(&err)))?;
        match info.state.as_str() {
            "closed" => Ok(()),
            "detached" => self.close_stopped(info).await,
            // No actor and not stopped: only a race with its start.
            _ => Err(failure::not_live()),
        }
    }

    /// Closes a session whose process went already. The transcript and the resume handle stay.
    async fn close_stopped(&self, info: Record) -> Result<(), Failed> {
        self.transcripts.register_session(&info.id).map_err(|err| public(&err))?;
        let recorded = Recorded {
            session_id: &info.id,
            pid: info.process_pid,
            start_token: &info.process_start_token,
            scope_unit: &info.process_scope_unit,
        };
        let doubt = self.reap_recorded(recorded).await;
        if let Some(doubt) = doubt {
            self.hold(&info.id, doubt);
        }
        let records = self.transcripts.records();
        let mut events = lost_runs(records, &info.id, 0).await.map_err(|err| public(&err))?;
        let mut closed = fugue_vendorstore::Event::new("VendorSessionClosed");
        "closed".clone_into(&mut closed.state);
        CloseReason::UserRequest.as_str().clone_into(&mut closed.close_reason);
        if doubt.is_none() { "proved" } else { "unknown" }.clone_into(&mut closed.stop_proof);
        events.push(closed);
        self.append_stopped(&info, events).await
    }
}
