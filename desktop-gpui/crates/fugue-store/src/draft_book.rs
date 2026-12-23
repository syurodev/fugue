//! The drafts kept for sessions across restarts (FUG-581), ported from `draftStorage.ts`: the text typed for a session
//! that was not sent, at most `MAX_DRAFTS` of them (the one typed in longest ago goes first), each cut at
//! `MAX_DRAFT_CHARS`. As in Electron, the new-session draft and attachments are not kept across restarts.

use serde_json::{json, Value};

pub const MAX_DRAFTS: usize = 50;
pub const MAX_DRAFT_CHARS: usize = 16_384;

/// The drafts, the one typed in last at the end. The words are the user's own: `Debug` shows the count.
#[derive(Default)]
pub(crate) struct DraftBook {
    drafts: Vec<(String, String)>,
}

impl std::fmt::Debug for DraftBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DraftBook").field("drafts", &self.drafts.len()).finish()
    }
}

/// Whether the text of a composer key is kept: a session's is, a new session's is not.
fn kept(key: &str) -> bool {
    !key.is_empty() && !key.starts_with("draft:")
}

fn cut(text: &str) -> &str {
    text.char_indices().nth(MAX_DRAFT_CHARS).map_or(text, |(at, _)| &text[..at])
}

impl DraftBook {
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.drafts.iter().find(|(held, _)| held == key).map(|(_, text)| text.as_str())
    }

    /// The text now typed for `key`; empty means there is no draft. True when the book changed.
    pub(crate) fn set(&mut self, key: &str, text: &str) -> bool {
        if !kept(key) || self.get(key).unwrap_or_default() == cut(text) {
            return false;
        }
        self.drafts.retain(|(held, _)| held != key);
        if !text.is_empty() {
            self.drafts.push((key.to_owned(), cut(text).to_owned()));
            let over = self.drafts.len().saturating_sub(MAX_DRAFTS);
            self.drafts.drain(..over);
        }
        true
    }

    /// The host accepted `sent` for `key`: the draft goes, unless more was typed since. True when the book changed.
    pub(crate) fn sent(&mut self, key: &str, sent: &str) -> bool {
        let same = self.get(key).is_some_and(|text| text.trim_end() == cut(sent).trim_end());
        same && self.set(key, "")
    }

    /// A file that does not parse gives no drafts.
    pub(crate) fn parse(bytes: &[u8]) -> Self {
        let mut book = Self::default();
        let Ok(Value::Array(list)) = serde_json::from_slice(bytes) else { return book };
        for pair in &list {
            if let (Some(key), Some(text)) = (pair.get(0).and_then(Value::as_str), pair.get(1).and_then(Value::as_str)) {
                book.set(key, text);
            }
        }
        book
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        Value::Array(self.drafts.iter().map(|(key, text)| json!([key, text])).collect()).to_string().into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_book_is_bounded_in_count_and_length_and_drops_the_oldest() {
        let mut book = DraftBook::default();
        for i in 0..60 {
            book.set(&format!("s{i}"), "text");
        }
        assert_eq!((book.drafts.len(), book.get("s9"), book.get("s10")), (MAX_DRAFTS, None, Some("text")));
        book.set("s10", "typed again");
        book.set("new", "x");
        assert_eq!(book.get("s10"), Some("typed again"), "the one typed in is not the oldest any more");
        book.set("big", &"é".repeat(MAX_DRAFT_CHARS + 10));
        assert_eq!(book.get("big").map(|t| t.chars().count()), Some(MAX_DRAFT_CHARS));
    }

    #[test]
    fn an_empty_text_and_an_accepted_send_remove_the_draft() {
        let mut book = DraftBook::default();
        assert!(book.set("a", "hello "));
        assert!(!book.set("a", "hello "), "no change, nothing to write");
        assert!(!book.sent("a", "other"));
        assert!(book.sent("a", "hello"));
        assert_eq!(book.get("a"), None);
        book.set("a", "x");
        assert!(book.set("a", ""));
        assert!(!book.set("draft:ws", "new session text"), "a new session's draft is not kept");
    }

    #[test]
    fn a_long_draft_the_host_took_whole_is_removed() {
        let mut book = DraftBook::default();
        let long = "a".repeat(MAX_DRAFT_CHARS + 100);
        book.set("a", &long);
        assert!(book.sent("a", &long));
    }

    #[test]
    fn a_round_trip_keeps_order_and_a_corrupt_file_gives_nothing() {
        let mut book = DraftBook::default();
        book.set("a", "một");
        book.set("b", "hai");
        let read = DraftBook::parse(&book.encode());
        assert_eq!((read.get("a"), read.get("b")), (Some("một"), Some("hai")));
        for bad in [&b"{"[..], b"{\"a\":1}", b"[[1,2],3]", b"\xff\xfe"] {
            assert!(DraftBook::parse(bad).drafts.is_empty());
        }
        assert!(!format!("{book:?}").contains("một"));
    }
}
