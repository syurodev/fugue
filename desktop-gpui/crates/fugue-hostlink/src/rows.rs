//! The transcript's row projection (FUG-409): the request a client builds for `TranscriptService.TranscriptRows`, the
//! window the host answers with, the text of one item (`TranscriptItem`) and the caps a window is read under.
//!
//! The host decides rows, groups, folds and wording; nothing here derives one. The window keeps the host's
//! records as they are (`pb` types) so the store can apply the contract above `TranscriptRowsRequest` to them.

use super::accounts::RpcFailure;
use super::error::LinkError;
use super::pb::transcript::{
    TranscriptItemResponse, TranscriptRowItem, TranscriptRowRecord, TranscriptRowsRequest, TranscriptRowsResponse, TranscriptView,
};

/// The host projects at most 3000 items at once and a row names at least one, so more rows than this is not a
/// window of this host. The same holds for the item presentations, which add the hidden items of the window.
pub const MAX_ROWS: usize = 6_000;
pub const MAX_ITEMS: usize = 12_000;
/// An id longer than this is not one of the host's (a session or item id is a UUID or a short key).
pub const MAX_ID_BYTES: usize = 256;
/// The most text of one message kept; the host redacts and bounds it already, this only bounds a faulty answer.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// The most message text one rows window carries: the host's budget is 8 MiB, and a window past twice that is not
/// the host's. One message is at most `MAX_TEXT_BYTES`.
pub const MAX_WINDOW_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// The most items one `transcript:<id>` snapshot and one `transcript-delta:<id>` snapshot are read for; the newest
/// are kept. The host projects at most 3000 items at once, and few items stream at the same time.
pub const MAX_SNAPSHOT_ITEMS: usize = 3_000;
pub const MAX_DELTA_ITEMS: usize = 256;

/// Cuts a text at `MAX_TEXT_BYTES` on a character boundary. True when it cut something.
pub fn clip(text: &mut String) -> bool {
    if text.len() <= MAX_TEXT_BYTES {
        return false;
    }
    let mut end = MAX_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    true
}

/// A view whose text is within the cap; one that had to be cut says so as the host's own cut does.
pub(crate) fn clipped_view(view: Option<TranscriptView>) -> TranscriptView {
    let mut view = view.unwrap_or_default();
    if clip(&mut view.text) {
        view.truncated = true;
    }
    view
}

/// Which rows a client asks for. At most one of the fields is set, in the host's order of precedence:
/// `turn_of_sequence`, then `from_sequence`, then `before_sequence`; none set is the newest window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowsRequest {
    pub before_sequence: u64,
    pub from_sequence: u64,
    pub turn_of_sequence: u64,
}

impl RowsRequest {
    pub fn newest() -> Self {
        Self::default()
    }

    pub fn older(before_sequence: u64) -> Self {
        Self { before_sequence, ..Self::default() }
    }

    pub fn from(from_sequence: u64) -> Self {
        Self { from_sequence, ..Self::default() }
    }

    pub fn turn_of(turn_of_sequence: u64) -> Self {
        Self { turn_of_sequence, ..Self::default() }
    }

    pub(crate) fn into_pb(self, session_id: &str) -> Result<TranscriptRowsRequest, LinkError> {
        if session_id.len() > MAX_ID_BYTES {
            return Err(LinkError::Protocol("a session id is too long"));
        }
        Ok(TranscriptRowsRequest {
            session_id: session_id.to_owned(),
            before_sequence: i64::try_from(self.before_sequence).map_err(|_| LinkError::Protocol("a sequence does not fit"))?,
            limit: 0,
            from_sequence: self.from_sequence,
            turn_of_sequence: self.turn_of_sequence,
        })
    }
}

/// One window of rows, as the host answered. `rows` are oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct RowsWindow {
    pub rows: Vec<TranscriptRowRecord>,
    pub items: Vec<TranscriptRowItem>,
    pub has_more: bool,
    /// The cursor of the next older window; 0 when `has_more` is false.
    pub next_before_sequence: u64,
    /// The session's last store sequence the projection read.
    pub sequence: u64,
    pub start_sequence: u64,
    pub end_sequence: u64,
    pub partial_turn: bool,
}

impl TryFrom<TranscriptRowsResponse> for RowsWindow {
    type Error = LinkError;

    fn try_from(response: TranscriptRowsResponse) -> Result<Self, LinkError> {
        if response.rows.len() > MAX_ROWS || response.items.len() > MAX_ITEMS {
            return Err(LinkError::Protocol("a rows window is larger than the host projects"));
        }
        let too_long = |id: &str| id.len() > MAX_ID_BYTES;
        if response.items.iter().any(|item| too_long(&item.item_id)) || response.rows.iter().any(|row| too_long(&row.key)) {
            return Err(LinkError::Protocol("a rows window names an id that is too long"));
        }
        let mut text = 0usize;
        for message in response.items.iter().filter_map(|item| item.message.as_ref()) {
            if message.text.len() > MAX_TEXT_BYTES {
                return Err(LinkError::Protocol("a rows window carries a message text that is too long"));
            }
            text += message.text.len();
        }
        if text > MAX_WINDOW_TEXT_BYTES {
            return Err(LinkError::Protocol("a rows window carries more message text than the host budgets"));
        }
        Ok(Self {
            rows: response.rows,
            items: response.items,
            has_more: response.has_more,
            next_before_sequence: u64::try_from(response.next_before_sequence).unwrap_or(0),
            sequence: response.sequence,
            start_sequence: response.start_sequence,
            end_sequence: response.end_sequence,
            partial_turn: response.partial_turn,
        })
    }
}

/// The text of one item at one revision, from the item read.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ItemText {
    pub item_id: String,
    pub revision: u64,
    pub sequence: u64,
    pub text: String,
    /// The host cut this text, or it was cut here at the cap.
    pub truncated: bool,
    /// The vault is locked: the host sends no content.
    pub content_locked: bool,
    /// The item's content as the host sent it (empty when locked); `full` reads the whole text from it, and only
    /// a "Show more" does.
    pub content: Vec<u8>,
}

impl ItemText {
    /// The whole text of a message, from the item's content (the view's text is the host's display cut of it);
    /// `None` when the content holds none. Cut at `MAX_TEXT_BYTES`, and then `truncated` is true.
    pub fn full(&self) -> Option<FullText> {
        content_text(&self.content)
    }
}

/// The whole text of a message and whether it was cut here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullText {
    pub text: String,
    pub truncated: bool,
}

/// The content of a user or assistant message: `{"Text": ...}`. Nothing else is read.
#[derive(serde::Deserialize)]
struct MessageContent {
    #[serde(rename = "Text")]
    text: String,
}

fn content_text(content_json: &[u8]) -> Option<FullText> {
    if content_json.is_empty() {
        return None;
    }
    let mut text = serde_json::from_slice::<MessageContent>(content_json).ok()?.text;
    let truncated = clip(&mut text);
    Some(FullText { text, truncated })
}

impl From<TranscriptItemResponse> for ItemText {
    fn from(response: TranscriptItemResponse) -> Self {
        let detail = response.item.unwrap_or_default();
        let content = detail.content_json;
        let entry = detail.entry.unwrap_or_default();
        let view = clipped_view(entry.view);
        Self {
            item_id: entry.item_id,
            revision: entry.revision,
            sequence: entry.sequence,
            text: view.text,
            truncated: view.truncated,
            content_locked: entry.content_locked,
            content: if entry.content_locked { Vec::new() } else { content },
        }
    }
}

/// What the store asks of the link. Each is a read; none waits on the UI thread.
pub enum RowsCommand {
    /// A rows read. `tag` comes back with the answer, so the store knows which of its reads answered.
    Read { session_id: String, tag: u64, request: RowsRequest },
    /// The text of one message item.
    Item { session_id: String, item_id: String },
    /// The typed detail of one opened row (`TranscriptItemDetail`, FUG-553).
    Detail { session_id: String, item_id: String, full: bool },
    /// A local image inside a workspace root (`ReadLocalImage`, FUG-554).
    LocalImage { session_id: String, workspace_id: String, root_name: String, path: String },
    /// A remote https image explicitly clicked by the user (`ReadRemoteImage`, FUG-554).
    RemoteImage { session_id: String, src: String },
}

/// What the link tells the store about a read.
pub enum RowsUpdate {
    Window {
        session_id: String,
        tag: u64,
        result: Result<Box<RowsWindow>, RpcFailure>,
    },
    Item {
        session_id: String,
        item_id: String,
        result: Result<ItemText, RpcFailure>,
    },
    Detail {
        session_id: String,
        item_id: String,
        full: bool,
        result: Result<Box<super::detail::ItemDetail>, RpcFailure>,
    },
    LocalImage {
        session_id: String,
        workspace_id: String,
        root_name: String,
        path: String,
        result: Result<super::image::ImagePayload, RpcFailure>,
    },
    RemoteImage {
        session_id: String,
        src: String,
        result: Result<super::image::ImagePayload, RpcFailure>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::transcript::{TranscriptDetail, TranscriptEntry, TranscriptMessageText, TranscriptView};

    fn response(rows: usize, items: usize) -> TranscriptRowsResponse {
        TranscriptRowsResponse {
            rows: (0..rows).map(|i| TranscriptRowRecord { key: format!("r{i}"), ..Default::default() }).collect(),
            items: (0..items).map(|i| TranscriptRowItem { item_id: format!("i{i}"), ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_request_carries_exactly_the_fields_it_was_built_with() {
        let pb = RowsRequest::from(7).into_pb("s1").unwrap();
        assert_eq!((pb.session_id.as_str(), pb.from_sequence, pb.before_sequence, pb.turn_of_sequence, pb.limit), ("s1", 7, 0, 0, 0));
        assert_eq!(RowsRequest::older(9).into_pb("s").unwrap().before_sequence, 9);
        assert_eq!(RowsRequest::turn_of(3).into_pb("s").unwrap().turn_of_sequence, 3);
        assert_eq!(RowsRequest::newest().into_pb("s").unwrap(), TranscriptRowsRequest { session_id: "s".into(), ..Default::default() });
    }

    #[test]
    fn a_sequence_that_does_not_fit_and_a_long_session_id_are_refused_before_sending() {
        assert!(RowsRequest::older(u64::MAX).into_pb("s").is_err());
        assert!(RowsRequest::newest().into_pb(&"x".repeat(MAX_ID_BYTES + 1)).is_err());
        assert!(RowsRequest::newest().into_pb(&"x".repeat(MAX_ID_BYTES)).is_ok());
    }

    #[test]
    fn a_window_decodes_and_a_negative_cursor_reads_as_none() {
        let mut r = response(2, 3);
        r.has_more = true;
        r.next_before_sequence = -4;
        r.sequence = 9;
        r.start_sequence = 5;
        let window = RowsWindow::try_from(r).unwrap();
        assert_eq!(
            (window.rows.len(), window.items.len(), window.next_before_sequence, window.sequence, window.start_sequence),
            (2, 3, 0, 9, 5)
        );
    }

    #[test]
    fn the_caps_hold_at_the_limit_and_refuse_one_over() {
        assert!(RowsWindow::try_from(response(MAX_ROWS, MAX_ITEMS)).is_ok());
        assert!(RowsWindow::try_from(response(MAX_ROWS + 1, 0)).is_err());
        assert!(RowsWindow::try_from(response(0, MAX_ITEMS + 1)).is_err());
        let mut long = response(0, 1);
        long.items[0].item_id = "x".repeat(MAX_ID_BYTES + 1);
        assert!(RowsWindow::try_from(long).is_err());
    }

    #[test]
    fn a_window_refuses_a_message_text_or_a_total_over_the_caps() {
        let with_text = |sizes: &[usize]| TranscriptRowsResponse {
            items: sizes
                .iter()
                .enumerate()
                .map(|(i, n)| TranscriptRowItem {
                    item_id: format!("i{i}"),
                    message: Some(TranscriptMessageText { text: "x".repeat(*n), ..Default::default() }),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        assert!(RowsWindow::try_from(with_text(&[MAX_TEXT_BYTES; 16])).is_ok());
        assert!(RowsWindow::try_from(with_text(&[MAX_TEXT_BYTES + 1])).is_err());
        assert!(RowsWindow::try_from(with_text(&[MAX_TEXT_BYTES; 17])).is_err());
    }

    #[test]
    fn a_window_keeps_the_message_of_each_item_as_the_host_sent_it() {
        let message = TranscriptMessageText {
            text: "hi".into(),
            truncated: true,
            omitted_bytes: 5,
            show_more_label: "Show more".into(),
            ..Default::default()
        };
        let mut r = response(0, 1);
        r.items[0].message = Some(message.clone());
        assert_eq!(RowsWindow::try_from(r).unwrap().items[0].message, Some(message));
    }

    #[test]
    fn a_window_keeps_the_time_and_copy_labels_and_the_compaction_times() {
        use crate::pb::transcript::{transcript_row_spec::Detail, TranscriptCompactedRow, TranscriptRowSpec};
        let message = TranscriptMessageText {
            time_label: "14:32".into(),
            time_full: "Dec 6, 2026, 14:32".into(),
            copy_label: "Copy markdown".into(),
            copied_label: "Copied".into(),
            ..Default::default()
        };
        let compacted =
            TranscriptCompactedRow { phase: "running".into(), started_unix_millis: 7, updated_unix_millis: 9, ..Default::default() };
        let mut r = response(0, 2);
        r.items[0].message = Some(message.clone());
        r.items[1].spec = Some(TranscriptRowSpec { detail: Some(Detail::Compacted(compacted.clone())), ..Default::default() });
        let window = RowsWindow::try_from(r).unwrap();
        assert_eq!(window.items[0].message, Some(message));
        assert_eq!(window.items[1].spec.as_ref().and_then(|s| s.detail.clone()), Some(Detail::Compacted(compacted)));
    }

    #[test]
    fn the_whole_text_of_an_item_comes_from_its_content_and_is_cut_at_the_cap() {
        let item = |content: &[u8], locked: bool| TranscriptItemResponse {
            item: Some(TranscriptDetail {
                entry: Some(TranscriptEntry {
                    item_id: "i".into(),
                    content_locked: locked,
                    view: Some(TranscriptView { text: "head".into(), truncated: true, ..Default::default() }),
                    ..Default::default()
                }),
                content_json: content.to_vec(),
            }),
        };
        let whole = ItemText::from(item(br#"{"Text":"head and tail"}"#, false));
        assert_eq!((whole.text.as_str(), whole.truncated), ("head", true));
        assert_eq!(whole.full(), Some(FullText { text: "head and tail".into(), truncated: false }));
        let big = format!(r#"{{"Text":"{}"}}"#, "y".repeat(MAX_TEXT_BYTES + 3));
        assert!(ItemText::from(item(big.as_bytes(), false)).full().is_some_and(|f| f.truncated && f.text.len() == MAX_TEXT_BYTES));
        assert_eq!(ItemText::from(item(b"not json", false)).full(), None);
        assert_eq!(ItemText::from(item(br#"{"Other":1}"#, false)).full(), None);
        assert_eq!(ItemText::from(item(br#"{"Text":"secret"}"#, true)).full(), None);
    }

    #[test]
    fn item_text_is_cut_on_a_character_boundary_at_the_cap() {
        let item = |text: String| TranscriptItemResponse {
            item: Some(TranscriptDetail {
                entry: Some(TranscriptEntry {
                    item_id: "i".into(),
                    revision: 4,
                    sequence: 8,
                    view: Some(TranscriptView { text, ..Default::default() }),
                    ..Default::default()
                }),
                content_json: Vec::new(),
            }),
        };
        let small = ItemText::from(item("hello".into()));
        assert_eq!((small.item_id.as_str(), small.revision, small.sequence, small.text.as_str()), ("i", 4, 8, "hello"));
        assert!(!small.truncated);
        let big = ItemText::from(item("é".repeat(MAX_TEXT_BYTES)));
        assert!(big.text.len() <= MAX_TEXT_BYTES && big.text.chars().all(|c| c == 'é') && big.truncated);
        assert_eq!(ItemText::from(TranscriptItemResponse::default()).text, "");
    }
}
