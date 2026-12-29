//! The one place where an observation is masked before it leaves the crate. Every cleartext field
//! that holds vendor text passes here. Item content and live partial text leave as written: they
//! are the protected payloads that the sealed store and the redacting transcript views handle. A
//! request's detail leaves as written too: the user approves exactly it.
//! Routing ids are bounded where they are read, not masked, or nothing could be matched.

use std::borrow::Cow;

use fugue_transcript::{Item, Metadata, Redactor};
use fugue_vendor_contract::{Asker, Observation, SlashCommand};

use crate::limits::prefix;

pub(crate) fn mask(redactor: &dyn Redactor, text: &mut String) {
    if let Cow::Owned(masked) = redactor.redact(text) {
        *text = masked;
    }
}

/// At most `max` bytes of `text`. Text over it is masked before it is cut, because a cut first
/// could leave half a secret unrecognised.
pub(crate) fn cut(redactor: &dyn Redactor, text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    prefix(&redactor.redact(text), max).to_owned()
}

pub(crate) fn command(redactor: &dyn Redactor, command: &mut SlashCommand) {
    mask(redactor, &mut command.name);
    mask(redactor, &mut command.description);
}

fn item(redactor: &dyn Redactor, item: &mut Item) {
    let Some(metadata) = &mut item.metadata else { return };
    let fields: [Option<&mut String>; 4] = match metadata {
        Metadata::AssistantMessage(m) => [Some(&mut m.model_id), None, None, None],
        Metadata::ToolCall(m) => [Some(&mut m.tool_name), Some(&mut m.task_id), Some(&mut m.worker_id), None],
        Metadata::Subagent(m) => [Some(&mut m.tool_name), Some(&mut m.task_id), Some(&mut m.model_id), Some(&mut m.report_sent)],
        Metadata::Quota(m) => [Some(&mut m.window), Some(&mut m.account_id), None, None],
        _ => return,
    };
    for field in fields.into_iter().flatten() {
        mask(redactor, field);
    }
}

pub(crate) fn observation(redactor: &dyn Redactor, o: &mut Observation) {
    let text = |t: &mut String| mask(redactor, t);
    o.records.iter_mut().for_each(|r| item(redactor, r));
    for update in &mut o.updates {
        item(redactor, &mut update.before);
        item(redactor, &mut update.after);
    }
    if let Some(init) = &mut o.init {
        for field in [&mut init.version, &mut init.session_id, &mut init.model, &mut init.permission_mode] {
            text(field);
        }
        init.slash_commands.iter_mut().for_each(|c| command(redactor, c));
    }
    o.commands.iter_mut().flatten().for_each(|c| command(redactor, c));
    if let Some(quota) = &mut o.quota {
        for window in &mut quota.windows {
            text(&mut window.name);
            text(&mut window.status);
        }
    }
    if let Some(request) = &mut o.server_request {
        text(&mut request.summary);
        if let Asker::Subagent(asker) = &mut request.asker {
            text(&mut asker.description);
        }
        for question in &mut request.questions {
            text(&mut question.header);
            text(&mut question.question);
            for option in &mut question.options {
                text(&mut option.label);
                text(&mut option.description);
            }
        }
    }
    if let Some(response) = &mut o.control_response {
        text(&mut response.subtype);
        text(&mut response.error);
    }
    if let Some(end) = &mut o.turn_end {
        text(&mut end.failure_code);
    }
    if let Some(activity) = &mut o.activity {
        text(&mut activity.name);
    }
    text(&mut o.title);
    text(&mut o.permission_mode);
    o.diagnostics.iter_mut().for_each(text);
}
