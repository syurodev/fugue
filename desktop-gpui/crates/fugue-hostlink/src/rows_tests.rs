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
