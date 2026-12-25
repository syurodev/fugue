//! The text of user and assistant messages and of thoughts inside a window: a window carries the
//! bounded text of each next to its annotations, so a client draws a row without reading the item.

use std::collections::HashMap;

use super::item::RowItem;
use super::kinds::REASONING_REDACTED;
use super::labels::*;
use super::spec::RowSpec;
use crate::annotate::{annotate_text, TextAnnotations};
use crate::item::Kind;
use crate::text::{opaque_debug, prefix};
use crate::time::{labels, Zone};

/// The most text of one message in a window: its first 64 KiB.
pub const MESSAGE_TEXT_CAP: usize = 64 << 10;
/// The most text of one response: far under the message cap of a client.
pub const MESSAGE_TEXT_BUDGET: usize = 8 << 20;

/// The text of one message at the revision of its item, and the wording around it.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct MessageText {
    pub text: String,
    /// The text is cut, and by how much. Both keep describing the cut when the text is deferred.
    pub truncated: bool,
    pub omitted_bytes: u64,
    /// The response budget left the text out: the client reads it later.
    pub text_deferred: bool,
    /// The vault is locked: no text goes out.
    pub locked: bool,
    /// The text is the live delta view of the item.
    pub streaming: bool,
    pub note: &'static str,
    pub show_more_label: &'static str,
    pub placeholder: &'static str,
    /// `14:32` and `Dec 6, 2026, 14:32` in the zone of the projection; empty for an unknown time.
    pub time_label: String,
    pub time_full: String,
    /// The copy action; empty on a message with no text to copy.
    pub copy_label: &'static str,
    pub copied_label: &'static str,
}

opaque_debug!(MessageText);

fn is_message(kind: Kind) -> bool {
    matches!(kind, Kind::UserMessage | Kind::AssistantMessage)
}

/// The text a window carries for one message, before the response budget. It never carries text of a
/// locked item.
pub(crate) fn message_text(item: &RowItem, zone: Option<&dyn Zone>) -> MessageText {
    let (time_label, time_full) = labels(item.created_at, zone);
    if item.locked {
        return MessageText { locked: true, placeholder: NOTE_LOCKED, time_label, time_full, ..MessageText::default() };
    }
    let text = prefix(&item.view.text, MESSAGE_TEXT_CAP);
    let cut = item.view.text.len() - text.len();
    let copy = !item.streaming && !text.is_empty();
    let truncated = cut > 0 || item.view.truncated;
    MessageText {
        text: text.to_string(),
        truncated,
        omitted_bytes: u64::try_from(cut).unwrap_or(u64::MAX).saturating_add(u64::try_from(item.view.omitted_bytes).unwrap_or(0)),
        streaming: item.streaming,
        note: if truncated { NOTE_CUT } else { "" },
        show_more_label: if truncated { LABEL_SHOW_MORE } else { "" },
        placeholder: NOTE_LOADING,
        time_label,
        time_full,
        copy_label: if copy { LABEL_COPY_MARKDOWN } else { "" },
        copied_label: if copy { LABEL_COPIED } else { "" },
        ..MessageText::default()
    }
}

/// The text of a thought: without the time and the copy wording. A redacted thought carries neither
/// text nor placeholder.
pub(crate) fn reasoning_text(item: &RowItem, zone: Option<&dyn Zone>) -> MessageText {
    if item.meta.reasoning_state == REASONING_REDACTED && !item.locked {
        return MessageText::default();
    }
    let mut text = message_text(item, zone);
    (text.time_label, text.time_full) = Default::default();
    (text.copy_label, text.copied_label) = ("", "");
    text
}

/// The text of every visible message and thought of a window under the response budget. Messages are
/// served first and thoughts get what is left; inside each class the newest come first, and from the
/// first text that no longer fits, that item and every older one of the class carry none.
pub(crate) fn message_texts(
    items: &[RowItem],
    specs: &HashMap<String, RowSpec>,
    budget: usize,
    zone: Option<&dyn Zone>,
) -> HashMap<String, MessageText> {
    let mut out = HashMap::new();
    let mut left = budget;
    for thoughts in [false, true] {
        let mut spent = false;
        for item in items.iter().rev() {
            let wanted = if thoughts { item.kind == Kind::Reasoning } else { is_message(item.kind) };
            if !wanted || specs.get(&item.id).is_some_and(|spec| spec.hidden) {
                continue;
            }
            let mut message = if thoughts { reasoning_text(item, zone) } else { message_text(item, zone) };
            // A redacted or locked thought has nothing to budget.
            if !thoughts || !message.text.is_empty() {
                if spent || message.text.len() > left {
                    spent = true;
                    message.text_deferred = true;
                    message.text = String::new();
                }
                left -= message.text.len();
            }
            out.insert(item.id.clone(), message);
        }
    }
    out
}

/// Drops the last word of a cut text, which may be the start of a link the cut broke.
pub(crate) fn trim_partial_tail(text: &str) -> &str {
    text.rfind([' ', '\t', '\n']).and_then(|at| text.get(..at)).unwrap_or("")
}

/// The annotations of the bounded text of a message; `None` for every other item.
pub(crate) fn message_annotations(item: &RowItem) -> Option<TextAnnotations> {
    if !is_message(item.kind) {
        return None;
    }
    let mut text = prefix(&item.view.text, MESSAGE_TEXT_CAP);
    let truncated = text.len() < item.view.text.len() || item.view.truncated;
    if truncated {
        text = trim_partial_tail(text);
    }
    let mut annotations = annotate_text(text, item.kind == Kind::UserMessage)?;
    annotations.truncated |= truncated;
    Some(annotations)
}
