//! The stored content of an item: read, masked, written back as the Go host writes it, and read as
//! the display view. The port of the content half of `internal/app/transcript_items.go` and of the
//! view types of `transcript_topics.go`.

use crate::services::vendor::FOLDER_TYPE;
use fugue_platform::errcode::{Code, Error};
use fugue_transcript::{
    build_view, fit_storage, ApprovalContent, AssistantMessageContent, CommandContent, Content, FileChangeContent, FileSummary, Kind,
    MessageFile, NoticeContent, PlanContent, ReasoningContent, Redactor, RowAttachment, SubagentContent, TaskLinkContent,
    TeamProposalContent, ToolCallContent, TurnDiffContent, TurnDiffFile, UserMessageContent, View as Shown, ViewKind, HOOK_OUTCOME_UNKNOWN,
};
use fugue_vendor_contract::composer::format_attachment_size;
use fugue_vendor_contract::{kind_of_media_type, AttachmentKind, MAX_ATTACHMENTS, MAX_FILE_REFERENCES};
use serde_json::{Map, Value};

/// The bytes a title, an input or a step of a view may have.
const MAX_SUMMARY_BYTES: usize = 4096;

/// The redacted name, event and result of one hook run.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Hook {
    pub(super) name: String,
    pub(super) event: String,
    pub(super) outcome: String,
    pub(super) exit_code: i64,
    pub(super) answered: bool,
}

/// A redacted display view.
#[derive(Clone, Default, PartialEq)]
pub(super) struct View {
    pub(super) text: String,
    pub(super) truncated: bool,
    pub(super) cut_at: usize,
    pub(super) omitted_bytes: usize,
    pub(super) files: Vec<FileSummary>,
    pub(super) title: String,
    pub(super) input: String,
    /// What a subagent was told to do; its description is the `input`.
    pub(super) prompt: String,
    pub(super) steps: Vec<String>,
    pub(super) hook: Option<Hook>,
    pub(super) exit_code: Option<i64>,
    pub(super) link: String,
    /// The files of a user message.
    pub(super) attachments: Vec<RowAttachment>,
}

impl View {
    pub(super) fn is_empty(&self) -> bool {
        self.text.is_empty() && self.title.is_empty() && self.input.is_empty() && self.steps.is_empty() && self.files.is_empty()
    }

    /// What the view holds in memory, for the cache bound.
    pub(super) fn size(&self) -> usize {
        let files: usize = self.files.iter().map(|file| 48 + file.header.len()).sum();
        let steps: usize = self.steps.iter().map(|step| 16 + step.len()).sum();
        let hook = self.hook.as_ref().map_or(0, |hook| 64 + hook.name.len() + hook.event.len() + hook.outcome.len());
        let sent: usize = self.attachments.iter().map(|file| 64 + file.name.len() + file.size_label.len() + file.path.len()).sum();
        192 + self.text.len() + self.title.len() + self.input.len() + self.link.len() + files + steps + hook + sent
    }
}

impl From<Shown> for View {
    fn from(shown: Shown) -> Self {
        Self {
            text: shown.text,
            truncated: shown.truncated,
            cut_at: shown.cut_at,
            omitted_bytes: shown.omitted_bytes,
            files: shown.files,
            ..Self::default()
        }
    }
}

fn corrupt() -> Error {
    Error::new(Code::Internal, "decode the stored transcript content")
}

/// The fields of one stored JSON object. A missing or null field is empty, as Go reads it.
struct Fields(Map<String, Value>);

impl Fields {
    fn text(&mut self, name: &str) -> Result<String, Error> {
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(text)) => Ok(text),
            Some(_) => Err(corrupt()),
        }
    }

    fn list(&mut self, name: &str) -> Result<Vec<Value>, Error> {
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => Ok(items),
            Some(_) => Err(corrupt()),
        }
    }

    fn texts(&mut self, name: &str) -> Result<Vec<String>, Error> {
        let text = |value| match value {
            Value::String(text) => Ok(text),
            Value::Null => Ok(String::new()),
            _ => Err(corrupt()),
        };
        self.list(name)?.into_iter().map(text).collect()
    }

    fn number(&mut self, name: &str) -> Result<Option<i64>, Error> {
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => value.as_i64().map(Some).ok_or_else(corrupt),
        }
    }
}

fn fields(value: Value) -> Result<Fields, Error> {
    match value {
        Value::Object(map) => Ok(Fields(map)),
        Value::Null => Ok(Fields(Map::new())),
        _ => Err(corrupt()),
    }
}

/// The stored content of an item of `kind`; `None` for the kinds that have none.
pub(super) fn decode(kind: Kind, data: &[u8]) -> Result<Option<Content>, Error> {
    if matches!(kind, Kind::Usage | Kind::Quota) {
        return Ok(None);
    }
    let mut f = fields(serde_json::from_slice(data).map_err(|_| corrupt())?)?;
    let content = match kind {
        Kind::UserMessage => {
            let file = |value| {
                let mut f = fields(value)?;
                Ok::<_, Error>(MessageFile {
                    name: f.text("Name")?,
                    media_type: f.text("Type")?,
                    size: f.number("Size")?.unwrap_or(0),
                    pieces: f.texts("Pieces")?,
                    image_id: f.text("ImageId")?,
                    path: f.text("Path")?,
                })
            };
            let files = f.list("Files")?.into_iter().map(file).collect::<Result<_, _>>()?;
            Content::UserMessage(UserMessageContent { text: f.text("Text")?, attachments: f.texts("Attachments")?, files })
        }
        Kind::AssistantMessage => Content::AssistantMessage(AssistantMessageContent { text: f.text("Text")? }),
        Kind::Reasoning => Content::Reasoning(ReasoningContent { text: f.text("Text")? }),
        Kind::ToolCall => {
            Content::ToolCall(ToolCallContent { title: f.text("Title")?, input: f.text("Input")?, output: f.text("Output")? })
        }
        Kind::FileChange => {
            Content::FileChange(FileChangeContent { path: f.text("Path")?, old_path: f.text("OldPath")?, diff: f.text("Diff")? })
        }
        Kind::Approval => Content::Approval(ApprovalContent { request: f.text("Request")? }),
        Kind::Plan => Content::Plan(PlanContent { steps: f.texts("Steps")? }),
        Kind::Subagent => Content::Subagent(SubagentContent {
            name: f.text("Name")?,
            description: f.text("Description")?,
            result: f.text("Result")?,
            prompt: f.text("Prompt")?,
        }),
        Kind::Command => Content::Command(CommandContent { name: f.text("Name")?, args: f.texts("Args")? }),
        Kind::TeamProposal => Content::TeamProposal(TeamProposalContent { plan: f.text("Plan")? }),
        Kind::TaskLink => Content::TaskLink(TaskLinkContent { summary: f.text("Summary")? }),
        Kind::Notice => Content::Notice(NoticeContent {
            text: f.text("Text")?,
            hook: f.text("Hook")?,
            event: f.text("Event")?,
            outcome: f.text("Outcome")?,
            exit_code: f.number("ExitCode")?,
            link: f.text("Link")?,
            sender: f.text("Sender")?,
        }),
        Kind::TurnDiff => {
            let file = |value| {
                let mut f = fields(value)?;
                Ok::<_, Error>(TurnDiffFile {
                    path: f.text("Path")?,
                    change: f.text("Change")?,
                    added: f.number("Added")?.unwrap_or(0),
                    removed: f.number("Removed")?.unwrap_or(0),
                })
            };
            let files = f.list("Files")?.into_iter().map(file).collect::<Result<_, _>>()?;
            Content::TurnDiff(TurnDiffContent { files, skipped: f.number("Skipped")?.unwrap_or(0) })
        }
        Kind::Usage | Kind::Quota | Kind::Unknown => {
            return Err(Error::new(Code::Internal, "stored transcript content has an unknown kind"))
        }
    };
    Ok(Some(content))
}

/// The string fields that can grow large, in the order Go fits them.
pub(super) fn large_fields(content: &mut Content) -> Vec<&mut String> {
    match content {
        Content::UserMessage(v) => vec![&mut v.text],
        Content::AssistantMessage(v) => vec![&mut v.text],
        Content::Reasoning(v) => vec![&mut v.text],
        Content::ToolCall(v) => vec![&mut v.title, &mut v.input, &mut v.output],
        Content::FileChange(v) => vec![&mut v.path, &mut v.old_path, &mut v.diff],
        Content::Approval(v) => vec![&mut v.request],
        Content::Subagent(v) => vec![&mut v.name, &mut v.description, &mut v.result, &mut v.prompt],
        Content::TeamProposal(v) => vec![&mut v.plan],
        Content::TaskLink(v) => vec![&mut v.summary],
        Content::Notice(v) => vec![&mut v.text, &mut v.hook, &mut v.event, &mut v.outcome, &mut v.sender],
        Content::Plan(_) | Content::Command(_) | Content::TurnDiff(_) | Content::Usage(_) | Content::Quota(_) => Vec::new(),
    }
}

/// The longest field; the later one on ties.
pub(super) fn largest(fields: Vec<&mut String>) -> Option<&mut String> {
    fields.into_iter().reduce(|best, next| if next.len() >= best.len() { next } else { best })
}

fn mask_in(text: &mut String, redactor: &dyn Redactor) {
    if let std::borrow::Cow::Owned(masked) = redactor.redact(text) {
        *text = masked;
    }
}

/// Masks every string of the content, each whole and before anything shortens it.
pub(super) fn redact(content: &mut Content, redactor: &dyn Redactor) {
    for field in large_fields(content) {
        mask_in(field, redactor);
    }
    match content {
        Content::UserMessage(v) => {
            v.attachments.iter_mut().for_each(|a| mask_in(a, redactor));
            v.files.iter_mut().for_each(|f| {
                mask_in(&mut f.name, redactor);
                mask_in(&mut f.path, redactor);
            });
        }
        Content::Plan(v) => v.steps.iter_mut().for_each(|s| mask_in(s, redactor)),
        Content::TurnDiff(v) => v.files.iter_mut().for_each(|f| mask_in(&mut f.path, redactor)),
        Content::Command(v) => {
            mask_in(&mut v.name, redactor);
            v.args.iter_mut().for_each(|a| mask_in(a, redactor));
        }
        Content::Notice(v) => mask_in(&mut v.link, redactor),
        _ => {}
    }
}

fn untab(text: &str) -> String {
    text.replace('\t', "    ")
}

fn summary(text: &str, redactor: &dyn Redactor) -> String {
    let clean = untab(&redactor.redact(text));
    if clean.len() <= MAX_SUMMARY_BYTES {
        return clean;
    }
    String::from_utf8_lossy(&fit_storage(clean.as_bytes(), MAX_SUMMARY_BYTES as i64).0).into_owned()
}

fn view_kind(kind: Kind) -> ViewKind {
    match kind {
        Kind::ToolCall => ViewKind::ToolOutput,
        Kind::FileChange => ViewKind::Diff,
        _ => ViewKind::Text,
    }
}

/// The redacted view of one item: the text cut to what a row shows, with the title, the input and
/// the steps a row needs without opening the item.
pub(super) fn item_view(mut content: Content, kind: Kind, redactor: &dyn Redactor) -> View {
    redact(&mut content, redactor);
    let shown = |kind, text: &str| View::from(build_view(kind, text, redactor));
    match content {
        Content::ToolCall(v) => {
            View { title: summary(&v.title, redactor), input: summary(&v.input, redactor), ..shown(ViewKind::ToolOutput, &v.output) }
        }
        Content::FileChange(v) => {
            View { title: summary(&v.path, redactor), input: summary(&v.old_path, redactor), ..shown(ViewKind::Diff, &v.diff) }
        }
        Content::Plan(v) => {
            let steps: Vec<String> = v.steps.iter().map(|step| summary(step, redactor)).collect();
            View { ..shown(ViewKind::Text, &steps.join("\n")) }.with_steps(steps)
        }
        Content::TurnDiff(v) => {
            let file = |f: TurnDiffFile| FileSummary {
                header: format!("{} {}", f.change, summary(&f.path, redactor)),
                added: usize::try_from(f.added).unwrap_or(0),
                removed: usize::try_from(f.removed).unwrap_or(0),
            };
            View { files: v.files.into_iter().map(file).collect(), ..View::default() }
        }
        Content::Subagent(v) => View {
            title: summary(&v.name, redactor),
            input: summary(&v.description, redactor),
            prompt: summary(&v.prompt, redactor),
            ..shown(ViewKind::Text, &v.result)
        },
        Content::Command(v) => {
            let args = v.args.join(" ");
            let joined = format!("{} {args}", v.name);
            View { title: summary(&v.name, redactor), input: summary(&args, redactor), ..shown(ViewKind::Text, joined.trim()) }
        }
        Content::Notice(v) if !v.hook.is_empty() => {
            let hook = Hook {
                name: summary(&v.hook, redactor),
                event: summary(&v.event, redactor),
                outcome: summary(&v.outcome, redactor),
                exit_code: v.exit_code.unwrap_or(0),
                answered: v.outcome != HOOK_OUTCOME_UNKNOWN,
            };
            View { hook: Some(hook), ..shown(ViewKind::ToolOutput, &v.text) }
        }
        Content::Notice(v) => View {
            title: summary(&v.sender, redactor),
            exit_code: v.exit_code,
            link: v.link.trim().to_owned(),
            ..shown(ViewKind::Text, &v.text)
        },
        Content::UserMessage(v) => View { attachments: attachments_of(v.files), ..shown(ViewKind::Text, &v.text) },
        mut other => largest(large_fields(&mut other)).map(|text| shown(view_kind(kind), text)).unwrap_or_default(),
    }
}

/// The files of a message as its row names them, never more than one message can have.
fn attachments_of(files: Vec<MessageFile>) -> Vec<RowAttachment> {
    let row = |file: MessageFile| {
        let kind = match kind_of_media_type(&file.media_type) {
            _ if !file.path.is_empty() && file.media_type == FOLDER_TYPE => "folder",
            _ if !file.path.is_empty() => "file",
            AttachmentKind::Image => "image",
            AttachmentKind::Pdf => "pdf",
            _ => "text",
        };
        let size_label = if kind == "folder" { "Folder".to_owned() } else { format_attachment_size(file.size) };
        let readable = kind == "image" && !file.pieces.is_empty();
        RowAttachment { name: file.name, kind: kind.to_owned(), size_label, readable, path: file.path }
    };
    files.into_iter().take(MAX_ATTACHMENTS + MAX_FILE_REFERENCES).map(row).collect()
}

impl View {
    fn with_steps(mut self, steps: Vec<String>) -> Self {
        self.steps = steps;
        self
    }
}

/// The full text and input a detail is built from, shaped like the view's text.
pub(super) fn detail_fields(mut content: Content) -> (String, String) {
    match content {
        Content::ToolCall(v) => (untab(&v.output), v.input),
        Content::FileChange(v) => (untab(&v.diff), String::new()),
        Content::Subagent(v) => (untab(&v.result), String::new()),
        Content::Notice(v) => (untab(&v.text), String::new()),
        Content::Command(v) => (untab(format!("{} {}", v.name, v.args.join(" ")).trim()), String::new()),
        Content::Plan(v) => (untab(&v.steps.join("\n")), String::new()),
        _ => (largest(large_fields(&mut content)).map(|text| untab(text)).unwrap_or_default(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_bound_counts_the_path_of_a_file() {
        let size = |path: String| View { attachments: vec![RowAttachment { path, ..Default::default() }], ..View::default() }.size();
        assert_eq!(size("p".repeat(4096)) - size(String::new()), 4096);
    }
}
