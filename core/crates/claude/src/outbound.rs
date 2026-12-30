//! The frames written to the CLI's stdin. Their bytes equal the Go host's: the same field order
//! and the same escaping of `<`, `>`, `&`, U+2028 and U+2029.

use base64::Engine;
use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::{Attachment, AttachmentKind};
use serde::Serialize;

/// The prefixes of the request ids; the session adds a unique suffix.
pub const INITIALIZE_ID_PREFIX: &str = "req-init-";
/// Prefix of an interrupt; the suffix is the turn id.
pub const INTERRUPT_ID_PREFIX: &str = "req-interrupt-";
/// Prefix of the interrupt that asks for a waiting message to be taken; the reader knows its answer by it.
pub const SEND_NOW_ID_PREFIX: &str = "req-send-now-";
/// Prefix of a permission mode switch.
pub const MODE_ID_PREFIX: &str = "req-mode-";
/// Prefix of a model switch.
pub const MODEL_ID_PREFIX: &str = "req-model-";
/// Prefix of a context usage request.
pub const USAGE_ID_PREFIX: &str = "req-usage-";
/// Prefix of the queued message and background task controls.
pub const TASK_ID_PREFIX: &str = "req-task-";
/// Prefix of a title generation.
pub const TITLE_ID_PREFIX: &str = "req-title-";
/// Prefix of the effort controls.
pub const EFFORT_ID_PREFIX: &str = "req-effort-";
/// Prefix of the MCP controls.
pub const MCP_ID_PREFIX: &str = "req-mcp-";

#[derive(Serialize)]
struct FlagSettings<'a> {
    #[serde(rename = "effortLevel")]
    effort_level: Option<&'a str>,
}

/// One control request. It has no `Debug`: it may carry a prompt or an authorization code.
#[derive(Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum ControlRequest<'a> {
    Initialize,
    /// `send_now` must only go to a CLI that listed `interrupt_send_now_v1`: another one reads the request as a
    /// stop.
    Interrupt {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        cancel_queued: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        send_now: bool,
        /// The waiting message `send_now` names. The CLI (2.1.358) takes every waiting one all the same.
        #[serde(skip_serializing_if = "Option::is_none")]
        message_uuid: Option<&'a str>,
    },
    SetPermissionMode {
        mode: &'a str,
    },
    /// An empty model resets to the account default.
    SetModel {
        #[serde(skip_serializing_if = "str::is_empty")]
        model: &'a str,
    },
    GetContextUsage,
    CancelAsyncMessage {
        uuid: &'a str,
    },
    StopTask {
        task_id: &'a str,
    },
    BackgroundTasks {
        tool_use_id: &'a str,
    },
    GenerateSessionTitle {
        description: &'a str,
        persist: bool,
    },
    #[serde(serialize_with = "flag_settings")]
    ApplyFlagSettings(Option<&'a str>),
    GetSettings,
    McpStatus,
    McpReconnect {
        name: &'a str,
    },
    McpToggle {
        name: &'a str,
        enabled: bool,
    },
    McpAuthenticate {
        name: &'a str,
    },
    McpOauthCallbackUrl {
        name: &'a str,
        #[serde(rename = "callbackUrl")]
        callback_url: &'a str,
    },
}

impl ControlRequest<'_> {
    /// The interrupt that stops the turn, with the queued messages or without them.
    pub const fn stop(cancel_queued: bool) -> Self {
        Self::Interrupt { cancel_queued, send_now: false, message_uuid: None }
    }
}

fn flag_settings<S: serde::Serializer>(effort: &Option<&str>, serializer: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(1))?;
    map.serialize_entry("settings", &FlagSettings { effort_level: *effort })?;
    map.end()
}

/// JSON as the Go encoder writes it.
pub(crate) fn encode(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    let json = serde_json::to_string(value).map_err(|_| Error::new(Code::Internal, "encode claude frame"))?;
    // These characters occur only inside strings.
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            other => out.push(other),
        }
    }
    Ok(out.into_bytes())
}

#[derive(Serialize)]
struct Envelope<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    request_id: &'a str,
    request: &'a ControlRequest<'a>,
}

/// The `control_request` line, without its newline.
pub fn control_request(request_id: &str, request: &ControlRequest<'_>) -> Result<Vec<u8>, Error> {
    encode(&Envelope { kind: "control_request", request_id, request })
}

#[derive(Serialize)]
struct Source<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: &'a str,
    data: String,
}

#[derive(Serialize)]
struct Block<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<Source<'a>>,
}

#[derive(Serialize)]
struct Payload<'a> {
    role: &'static str,
    content: Vec<Block<'a>>,
}

#[derive(Serialize)]
struct UserMessage<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    uuid: &'a str,
    message: Payload<'a>,
}

/// The user line of a send or a steer: the text, then each image and PDF in base64, each with
/// its note after it.
pub fn user_message(uuid: &str, text: &str, attachments: &[Attachment]) -> Result<Vec<u8>, Error> {
    let mut content = Vec::with_capacity(1 + attachments.len());
    if !text.is_empty() {
        content.push(Block { kind: "text", text, source: None });
    }
    for a in attachments {
        let kind = if a.kind() == AttachmentKind::Pdf { "document" } else { "image" };
        let data = base64::engine::general_purpose::STANDARD.encode(a.data.as_slice());
        content.push(Block { kind, text: "", source: Some(Source { kind: "base64", media_type: &a.media_type, data }) });
        if !a.note.is_empty() {
            content.push(Block { kind: "text", text: &a.note, source: None });
        }
    }
    encode(&UserMessage { kind: "user", uuid, message: Payload { role: "user", content } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_a_text_block_right_after_its_file() {
        let file =
            |note: &str| Attachment { name: "a.png".into(), media_type: "image/png".into(), data: vec![0, 1, 2].into(), note: note.into() };
        let line = user_message("u", "look", &[file("the first"), file("")]).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&line).unwrap();
        let blocks = value["message"]["content"].as_array().unwrap();
        let kinds: Vec<_> = blocks.iter().map(|block| block["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["text", "image", "text", "image"]);
        assert_eq!(blocks[2]["text"], "the first");
    }
}
