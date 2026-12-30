//! The stored content written back byte for byte as the Go host's `json.Marshal` writes it.

use std::fmt::Write;

use fugue_transcript::{Content, MessageFile, TurnDiffFile};
use serde_json::Value;

/// A JSON string as Go's `encoding/json` writes it: `<`, `>`, `&` and the two line separators are
/// escaped too.
fn quoted(out: &mut String, text: &str) {
    let plain = Value::from(text).to_string();
    for c in plain.chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                // Writing into a `String` cannot fail.
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            other => out.push(other),
        }
    }
}

/// An object written field by field, in the order Go declares them.
struct Object(String);

impl Object {
    fn new() -> Self {
        Self(String::from("{"))
    }

    fn name(&mut self, name: &str) {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        quoted(&mut self.0, name);
        self.0.push(':');
    }

    fn text(mut self, name: &str, value: &str) -> Self {
        self.name(name);
        quoted(&mut self.0, value);
        self
    }

    fn optional(self, name: &str, value: &str) -> Self {
        if value.is_empty() {
            self
        } else {
            self.text(name, value)
        }
    }

    /// A list of strings; Go writes an empty redacted slice as null.
    fn texts(mut self, name: &str, values: &[String]) -> Self {
        self.name(name);
        if values.is_empty() {
            self.0.push_str("null");
            return self;
        }
        self.0.push('[');
        for (at, value) in values.iter().enumerate() {
            if at > 0 {
                self.0.push(',');
            }
            quoted(&mut self.0, value);
        }
        self.0.push(']');
        self
    }

    /// The files of a message, which the Go host does not write: left out when there are none, so that
    /// a message without files is stored as the Go host stores it.
    fn files(self, files: &[MessageFile]) -> Self {
        if files.is_empty() {
            return self;
        }
        let file = |f: &MessageFile| {
            let o = Object::new().text("Name", &f.name).text("Type", &f.media_type).raw("Size", &f.size.to_string());
            o.texts("Pieces", &f.pieces).optional("ImageId", &f.image_id).optional("Path", &f.path).end()
        };
        let list = format!("[{}]", files.iter().map(file).collect::<Vec<_>>().join(","));
        self.raw("Files", &list)
    }

    fn raw(mut self, name: &str, value: &str) -> Self {
        self.name(name);
        self.0.push_str(value);
        self
    }

    fn end(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

/// The content as Go's `json.Marshal` writes it.
pub(super) fn encode(content: &Content) -> String {
    let o = Object::new();
    match content {
        Content::UserMessage(v) => o.text("Text", &v.text).texts("Attachments", &v.attachments).files(&v.files),
        Content::AssistantMessage(v) => o.text("Text", &v.text),
        Content::Reasoning(v) => o.text("Text", &v.text),
        Content::ToolCall(v) => o.text("Title", &v.title).text("Input", &v.input).text("Output", &v.output),
        Content::FileChange(v) => o.text("Path", &v.path).text("OldPath", &v.old_path).text("Diff", &v.diff),
        Content::Approval(v) => o.text("Request", &v.request),
        Content::Plan(v) => o.texts("Steps", &v.steps),
        Content::Subagent(v) => {
            o.text("Name", &v.name).text("Description", &v.description).text("Result", &v.result).optional("Prompt", &v.prompt)
        }
        Content::Command(v) => o.text("Name", &v.name).texts("Args", &v.args),
        Content::TeamProposal(v) => o.text("Plan", &v.plan),
        Content::TaskLink(v) => o.text("Summary", &v.summary),
        Content::Notice(v) => {
            let o = o.text("Text", &v.text).optional("Hook", &v.hook).optional("Event", &v.event).optional("Outcome", &v.outcome);
            let o = match v.exit_code {
                Some(code) => o.raw("ExitCode", &code.to_string()),
                None => o,
            };
            // Of an agent's report or message alone, which the Go host never stored.
            o.optional("Link", &v.link).optional("Sender", &v.sender)
        }
        Content::TurnDiff(v) => {
            let file = |f: &TurnDiffFile| {
                Object::new()
                    .text("Path", &f.path)
                    .text("Change", &f.change)
                    .raw("Added", &f.added.to_string())
                    .raw("Removed", &f.removed.to_string())
                    .end()
            };
            // Go writes `null` for no diff at all and `[]` for one whose files were all skipped.
            let files = if v.files.is_empty() && v.skipped == 0 {
                "null".to_owned()
            } else {
                format!("[{}]", v.files.iter().map(file).collect::<Vec<_>>().join(","))
            };
            o.raw("Files", &files).raw("Skipped", &v.skipped.to_string())
        }
        Content::Usage(_) | Content::Quota(_) => o,
    }
    .end()
}
