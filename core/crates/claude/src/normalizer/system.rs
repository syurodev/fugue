//! system/init, status, permission_denied and the dispatch of the other system subtypes.

use fugue_transcript::{Kind, Metadata, NoticeContent};
use fugue_vendor_contract::{is_format, Init, Observation, SlashCommand};

use super::{records, updates, Frame, Normalizer, INFO};
use crate::limits::{MAX_COMMANDS, MAX_ID_BYTES};
use crate::redact::cut;
use crate::wire::Read;

pub(super) const DENIED: &str = "denied";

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

    /// A blank or `requesting` status is live activity; any other is a notice the CLI repeats as a
    /// heartbeat, and a repeat revises it.
    fn status_frame(&mut self, frame: &Frame<'_>) -> Observation {
        let Ok(status) = frame.body.str("status") else { return self.unsupported(&frame.env, "system/status") };
        if status.is_empty() || status == "requesting" {
            self.status = None;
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
        let read = || -> Read<_> {
            body.str("cwd")?;
            body.strings("tools")?;
            let init = Init {
                version: body.str("claude_code_version")?,
                session_id: body.str("session_id")?,
                model: body.str("model")?,
                permission_mode: body.str("permissionMode")?,
                slash_commands: Vec::new(),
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
