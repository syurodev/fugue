//! system/init, status, permission_denied and the dispatch of the other system subtypes.

use fugue_transcript::{Kind, Metadata, NoticeContent};
use fugue_vendor_contract::{is_format, Init, Observation, SlashCommand};

use super::{records, updates, Frame, Normalizer, INFO};
use crate::limits::{MAX_COMMANDS, MAX_ID_BYTES};
use crate::redact::cut;
use crate::wire::Read;

pub(super) const DENIED: &str = "denied";
/// What `system/init` lists when an interrupt may ask for a waiting message to be taken at once.
const SEND_NOW: &str = "interrupt_send_now_v1";
/// What it lists when an interrupt may cancel the queued messages too.
const CANCEL_QUEUED: &str = "interrupt_cancel_queued_v1";
/// The capabilities of one list that are read.
const MAX_CAPABILITIES: usize = 256;

/// The mode the CLI calls `manual` is the protocol's `default`.
pub(super) fn normalize_mode(mode: String) -> String {
    if mode == "manual" {
        "default".to_owned()
    } else {
        mode
    }
}

/// Subtypes whose content shows through a recorded row, or is bookkeeping.
fn silent(subtype: &str) -> bool {
    matches!(
        subtype,
        "task_updated"
            | "background_tasks_changed"
            | "hook_progress"
            | "local_command_output"
            | "files_persisted"
            | "memory_recall"
            | "vcs_state_changed"
            | "control_request_progress"
            | "elicitation_complete"
            | "session_state_changed"
            | "worker_shutting_down"
    )
}

impl Normalizer {
    pub(super) fn system(&mut self, frame: &Frame<'_>) -> Observation {
        match frame.env.subtype.as_str() {
            "init" => self.init_frame(frame),
            "permission_denied" => self.permission_denied(frame),
            "status" => self.status_frame(frame),
            "hook_started" => self.hook_started(frame),
            "hook_response" => self.hook_response(frame),
            "thinking_tokens" => self.thinking_tokens(frame),
            "permission_check_status" => self.permission_check(frame),
            "compact_boundary" => self.compact_boundary(frame),
            "api_retry" => self.api_retry(frame),
            "task_started" | "task_progress" | "task_notification" => self.task_frame(frame),
            "commands_changed" => self.commands_changed(frame),
            "session_title_changed" => self.title_changed(frame),
            "code_change_published" => self.code_change(frame),
            "informational" => self.informational(frame),
            "notification" => self.notification(frame),
            "mirror_error" => self.system_notice(
                &frame.env,
                super::WARNING,
                "transcript_mirror_error",
                "Claude could not mirror the session transcript to its store",
            ),
            "model_refusal_fallback" => self.refusal_fallback(frame),
            "model_refusal_no_fallback" => self.system_notice(
                &frame.env,
                super::WARNING,
                "model_refusal_no_fallback",
                "Claude declined the request and no fallback model was available. Rephrase the request or switch to another model.",
            ),
            "plugin_install" => self.plugin_install(frame),
            "session_writes_lost" => self.writes_lost(frame),
            other if silent(other) => Observation::default(),
            other => {
                let label = format!("system/{other}");
                self.unsupported(&frame.env, &label)
            }
        }
    }

    /// The status of the turn, and the permission mode in effect when the frame names it. A status
    /// that is none and names a mode only reports it (after a switch, and when the CLI left plan
    /// mode itself): it is no request, and it leaves the activity and an open status as they are.
    /// The end of a compaction is a blank status too, and says so with its result.
    ///
    /// The mode is read as that of `system/init` is: recorded as named, and sent back to a CLI only
    /// when it is one Fugue may set.
    fn status_frame(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = body.str("status").and_then(|status| Ok((status, body.str("permissionMode")?)));
        let Ok((status, mode)) = read else { return self.unsupported(&frame.env, "system/status") };
        let permission_mode = normalize_mode(cut(self.redactor.as_ref(), &mode, MAX_ID_BYTES));
        let reports_only = status.is_empty() && !permission_mode.is_empty() && body.get("compact_result").is_none();
        // Read before the blank status forgets the open notice.
        let error = body.str("compact_error").unwrap_or_default();
        let ended = body.str("compact_result").map(|result| self.compaction_result(&result, &error)).unwrap_or_default();
        let mut observation = if reports_only { Observation::default() } else { self.turn_status(frame, status) };
        observation.updates.extend(ended);
        Observation { permission_mode, ..observation }
    }

    /// A blank or `requesting` status is live activity; any other is a notice the CLI repeats as a
    /// heartbeat, and a repeat revises it.
    fn turn_status(&mut self, frame: &Frame<'_>, status: String) -> Observation {
        if status.is_empty() || status == "requesting" {
            self.forget_status();
            self.activity.name = "requesting".to_owned();
            return Observation::default();
        }
        self.activity.name = cut(self.redactor.as_ref(), &status, MAX_ID_BYTES);
        let status = cut(self.redactor.as_ref(), &status, MAX_ID_BYTES);
        if let Some((item, open)) = &mut self.status {
            if *open == status {
                return updates(vec![super::revise(item, |_| {})]);
            }
        }
        let content = NoticeContent { text: status.clone(), ..NoticeContent::default() };
        let item = self.notice(&frame.env, INFO, "status", content);
        self.status = Some((item.clone(), status));
        records(vec![item])
    }

    fn init_frame(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        // Read on its own: a list that is absent or not one of strings offers nothing and refuses no init.
        let listed = body.strings("capabilities").ok().flatten().unwrap_or_default();
        let lists = |name| listed.iter().take(MAX_CAPABILITIES).any(|capability| capability == name);
        let (send_now, cancel_queued) = (lists(SEND_NOW), lists(CANCEL_QUEUED));
        let read = || -> Read<_> {
            body.str("cwd")?;
            body.strings("tools")?;
            let init = Init {
                // Anything but a plain "none" or nothing: also what cannot be read.
                on_key: body.str("apiKeySource").map_or(true, |source| !source.is_empty() && source != "none"),
                version: body.str("claude_code_version")?,
                session_id: body.str("session_id")?,
                model: body.str("model")?,
                permission_mode: body.str("permissionMode")?,
                slash_commands: Vec::new(),
                send_now,
                cancel_queued,
            };
            Ok((init, body.strings("slash_commands")?, body.strings("terminal_slash_commands")?))
        };
        let Ok((mut init, commands, terminal)) = read() else { return self.unsupported(&frame.env, "system/init") };
        for field in [&mut init.version, &mut init.session_id, &mut init.model, &mut init.permission_mode] {
            *field = cut(self.redactor.as_ref(), field, MAX_ID_BYTES);
        }
        let mut terminal = terminal.unwrap_or_default();
        terminal.truncate(MAX_COMMANDS);
        self.terminal_commands = terminal;
        init.slash_commands = self.describe_commands(commands.unwrap_or_default(), &self.terminal_commands);
        let permission_mode = normalize_mode(init.permission_mode.clone());
        self.init = Some(init.clone());
        Observation { init: Some(init), permission_mode, ..Observation::default() }
    }

    /// The vendor's list without the terminal-only commands and the names that do not read as
    /// written, in its order, with descriptions.
    pub(super) fn describe_commands(&self, commands: Vec<String>, terminal: &[String]) -> Vec<SlashCommand> {
        commands
            .into_iter()
            .take(MAX_COMMANDS)
            .filter(|name| !terminal.contains(name))
            // A name is typed back to the vendor as it is, so it cannot be cleaned.
            .filter(|name| !name.chars().any(|c| c.is_control() || is_format(c)))
            .map(|mut name| {
                name = cut(self.redactor.as_ref(), &name, MAX_ID_BYTES);
                let description = self.command_descriptions.get(&name).cloned().unwrap_or_default();
                SlashCommand { name, description }
            })
            .collect()
    }

    fn permission_denied(&mut self, frame: &Frame<'_>) -> Observation {
        let label = "system/permission_denied";
        let body = &frame.body;
        let read = || -> Read<_> {
            body.str("tool_name")?;
            body.str("message")?;
            body.str("tool_use_id")
        };
        let id = match read() {
            Ok(id) if !id.is_empty() => id,
            _ => return self.unsupported(&frame.env, label),
        };
        if self.items.get(&id).is_none() && self.released.has(&id) {
            return Observation::default();
        }
        // Only a tool call can be denied.
        if !self.is_kind(&id, Kind::ToolCall) {
            return self.unsupported(&frame.env, label);
        }
        let update = self.update(&id, |item| {
            if let Some(Metadata::ToolCall(meta)) = &mut item.metadata {
                meta.status = DENIED.to_owned();
            }
        });
        updates(update.into_iter().collect())
    }
}
