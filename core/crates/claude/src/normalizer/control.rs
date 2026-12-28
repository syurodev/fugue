//! The vendor's answers to the adapter's control requests, its withdrawal of its own requests, and
//! the notice of an answer it never acknowledged.

use fugue_platform::redact::Secret;
use fugue_transcript::{Content, Metadata, NoticeMetadata, Redactor};
use fugue_vendor_contract::{sanitize_description_masked, sanitize_label, ControlResponse, Observation, SlashCommand};

use super::{notice_text, records, system::normalize_mode, Frame, Normalizer, INFO, WARNING};
use crate::limits::{safe_id, MAX_COMMANDS, MAX_CONTROL_ANSWER, MAX_ID_BYTES};
use crate::redact::{cut, mask};
use crate::wire::{self, Obj, Read};
use crate::INITIALIZE_ID_PREFIX;

/// The built-in commands of the CLI that only its terminal runs. A `system/init` names them, the
/// `initialize` answer does not, so this stands in until the first one (CLI 2.1).
const TERMINAL_BUILTINS: [&str; 4] = ["color", "doctor", "focus", "reload-plugins"];

/// One entry of a command list, bounded.
struct Entry {
    /// As the entry names itself.
    name: String,
    /// As `system/init` lists it: a synced skill goes by its qualified alias there.
    listed: String,
    description: String,
    builtin: bool,
}

fn entries(redactor: &dyn Redactor, entries: Vec<Obj<'_>>) -> Read<Vec<Entry>> {
    entries
        .into_iter()
        .take(MAX_COMMANDS)
        .map(|entry| {
            let name = entry.str("name")?;
            let mut text = entry.str("menuDescription")?;
            let long = entry.str("description")?;
            if text.trim().is_empty() {
                text = long;
            }
            let name = name.strip_prefix('/').unwrap_or(&name);
            let qualified = entry.strings("aliases").ok().flatten().and_then(|aliases| {
                aliases.into_iter().find(|alias| alias.strip_suffix(name).is_some_and(|namespace| namespace.ends_with(':')))
            });
            let listed = cut(redactor, qualified.as_deref().unwrap_or(name), MAX_ID_BYTES);
            let name = cut(redactor, name, MAX_ID_BYTES);
            let description = sanitize_description_masked(&text, |mut line| {
                mask(redactor, &mut line);
                line
            });
            Ok(Entry { name, listed, description, builtin: entry.bool("builtin").unwrap_or(false) })
        })
        .collect()
}

/// The fields the adapter reads from an answer's payload; unreadable ones read as empty.
fn answer_mode(payload: &Obj<'_>) -> Read<String> {
    payload.str("model")?;
    for field in ["totalTokens", "rawMaxTokens", "maxTokens", "autoCompactThreshold"] {
        payload.int(field)?;
    }
    payload.float("percentage")?;
    payload.bool("isAutoCompactEnabled")?;
    for category in payload.objects("categories")? {
        category.str("name")?;
        category.int("tokens")?;
        category.bool("isDeferred")?;
    }
    let mode = payload.str("mode")?;
    let current = payload.str("current_permission_mode")?;
    Ok(if mode.is_empty() { current } else { mode })
}

impl Normalizer {
    /// An answer is routed by its request id; one without an id stays a notice.
    pub(super) fn control_response(&mut self, frame: &Frame<'_>) -> Observation {
        let response = frame.body.obj("response");
        let read = |r: &Obj<'_>| -> Read<_> {
            Ok(ControlResponse { request_id: r.str("request_id")?, subtype: r.str("subtype")?, error: r.str("error")? })
        };
        let parsed = response.and_then(|r| Ok((read(&r)?, r)));
        let (mut answer, response) = match parsed {
            Ok((answer, response)) if !answer.request_id.is_empty() && safe_id(&answer.request_id) => (answer, response),
            _ => return self.unsupported(&frame.env, "control_response"),
        };
        answer.subtype = cut(self.redactor.as_ref(), &answer.subtype, MAX_ID_BYTES);
        answer.error = cut(self.redactor.as_ref(), &answer.error, crate::limits::MAX_RESUMABLE_RESULT);
        // The raw bytes still route; only a payload of a readable shape is read here.
        let raw = response.get("response");
        if let Some(raw) = raw {
            // An answer over the cap is still routed, without its payload.
            match raw.get().len() {
                len if len <= MAX_CONTROL_ANSWER => self.control_answers.insert_sized(&answer.request_id, raw.get().to_owned(), len),
                _ => drop(self.control_answers.take(&answer.request_id)),
            }
        }
        let payload = raw.and_then(|raw| Obj::parse(raw.get()).ok());
        if answer.subtype == "success" {
            self.note_send_now(&answer.request_id, raw.map(|raw| raw.get()));
        }
        let initialize = answer.subtype == "success" && answer.request_id.starts_with(INITIALIZE_ID_PREFIX);
        let mut mode = String::new();
        let mut listed = None;
        if let Some(payload) = &payload {
            if let Ok(read) = answer_mode(payload) {
                mode = read;
                if let Some(commands) = payload.get("commands") {
                    self.remember_descriptions(commands);
                    if initialize {
                        listed = self.first_commands(commands);
                    }
                }
            }
        }
        let mode = cut(self.redactor.as_ref(), &mode, MAX_ID_BYTES);
        let permission_mode = if answer.subtype == "success" { normalize_mode(mode) } else { String::new() };
        Observation { control_response: Some(answer), permission_mode, commands: listed, ..Observation::default() }
    }

    /// The command list of the `initialize` answer, for the time before the first `system/init`:
    /// the CLI sends that only with the first turn. A list already known is left as it is.
    fn first_commands(&mut self, raw: &serde_json::value::RawValue) -> Option<Vec<SlashCommand>> {
        if self.init.is_some() {
            return None;
        }
        let list = wire::objects(raw).and_then(|list| entries(self.redactor.as_ref(), list)).ok()?;
        let terminal: Vec<String> = list
            .iter()
            .filter(|entry| entry.builtin && TERMINAL_BUILTINS.contains(&entry.name.as_str()))
            .map(|entry| entry.listed.clone())
            .collect();
        let names: Vec<String> = list.into_iter().map(|entry| entry.listed).filter(|name| !name.is_empty()).collect();
        if names.is_empty() {
            return None;
        }
        let commands = self.describe_commands(names, &terminal);
        self.init.get_or_insert_default().slash_commands.clone_from(&commands);
        Some(commands)
    }

    /// The raw payload of the answer to `request_id`, taken once: the input of this crate's
    /// decoders, which mask what they return.
    pub fn take_control_answer(&mut self, request_id: &str) -> Option<Secret<String>> {
        self.control_answers.take(request_id).map(Secret::new)
    }

    /// Descriptions of the initialize answer, applied to a list already recorded.
    fn remember_descriptions(&mut self, raw: &serde_json::value::RawValue) {
        let Ok(list) = wire::objects(raw).and_then(|list| entries(self.redactor.as_ref(), list)) else { return };
        self.command_descriptions.clear();
        for entry in list {
            for name in [entry.name, entry.listed] {
                if !name.is_empty() && !entry.description.is_empty() {
                    self.command_descriptions.insert(name, entry.description.clone());
                }
            }
        }
        let Some(init) = &mut self.init else { return };
        for command in init.slash_commands.iter_mut().filter(|c| c.description.is_empty()) {
            command.description = self.command_descriptions.get(&command.name).cloned().unwrap_or_default();
        }
    }

    /// The `commands` of a commands_changed frame: names, or objects with descriptions.
    fn changed_names(&mut self, raw: &serde_json::value::RawValue) -> Read<Vec<String>> {
        if let Ok(names) = wire::strings(raw) {
            return Ok(names);
        }
        let list = entries(self.redactor.as_ref(), wire::objects(raw)?)?;
        let names: Vec<String> = list.iter().map(|entry| entry.listed.clone()).filter(|n| !n.is_empty()).collect();
        // Objects without one name are no command list: they must not empty the menu.
        if names.is_empty() {
            return Err(wire::Bad);
        }
        for entry in list {
            let described = !entry.listed.is_empty() && !entry.description.is_empty();
            if described && self.command_descriptions.len() < 4 * MAX_COMMANDS {
                self.command_descriptions.insert(entry.listed, entry.description);
            }
        }
        Ok(names)
    }

    pub(super) fn commands_changed(&mut self, frame: &Frame<'_>) -> Observation {
        let label = "system/commands_changed";
        let body = &frame.body;
        let read = body.strings("slash_commands").and_then(|list| Ok((list, body.strings("terminal_slash_commands")?)));
        let Ok((mut list, mut terminal)) = read else { return self.unsupported(&frame.env, label) };
        if let Some(terminal) = &mut terminal {
            terminal.truncate(MAX_COMMANDS);
        }
        if list.is_none() {
            if let Some(raw) = body.get("commands") {
                let Ok(names) = self.changed_names(raw) else { return self.unsupported(&frame.env, label) };
                list = Some(names);
            }
        }
        let Some(mut list) = list else { return Observation::default() };
        list.truncate(MAX_COMMANDS);
        let commands = self.describe_commands(list, terminal.as_deref().unwrap_or(&self.terminal_commands));
        self.init.get_or_insert_default().slash_commands.clone_from(&commands);
        Observation { commands: Some(commands), ..Observation::default() }
    }

    /// The CLI withdrew a request of its own: the host closes what it relayed.
    pub(super) fn control_cancel(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = || -> Read<_> {
            let own = body.str("request_id")?;
            let inner = body.obj("response")?.str("request_id")?;
            Ok(if own.is_empty() { inner } else { own })
        };
        let id = match read() {
            Ok(id) if !id.is_empty() && safe_id(&id) => id,
            _ => return self.unsupported(&frame.env, "control_cancel_request"),
        };
        self.inbound.forget(&id);
        let mut observation = self.system_notice(
            &frame.env,
            INFO,
            "request_cancelled",
            "Claude cancelled its pending request, so any approval card for it is closed",
        );
        observation.cancelled_request_id = id;
        observation
    }

    /// The notice for an answer the CLI did not echo in time.
    pub fn unacknowledged_answer(&mut self, request_id: &str) -> Observation {
        let label = sanitize_label(request_id);
        let metadata = NoticeMetadata { level: WARNING.to_owned(), code: "answer_unacknowledged".to_owned(), ..NoticeMetadata::default() };
        let content: Content =
            notice_text("Claude has not acknowledged your answer to its request. If the session does not continue, stop it.");
        let turn = self.current_turn();
        let item = self.item(
            format!("notice-unacknowledged-{label}"),
            turn.clone(),
            format!("control-{label}"),
            Metadata::Notice(metadata),
            content,
        );
        let mut observation = records(vec![item]);
        self.settle(&mut observation, &turn);
        crate::redact::observation(self.redactor.as_ref(), &mut observation);
        observation
    }
}
