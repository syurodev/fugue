//! Unit tests for `DetailCache` and `RowsState` detail handling (FUG-553).

use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
use fugue_hostlink::{
    DetailBody, DetailText, ItemDetail, Live, RowsWindow, RpcFailure, CODE_ITEM_NOT_FOUND, CODE_ITEM_NOT_OPENABLE,
};

use super::*;

fn sample_detail(item_id: &str, text: &str, locked: bool) -> Box<ItemDetail> {
    Box::new(ItemDetail {
        item_id: item_id.into(),
        revision: 1,
        content_locked: locked,
        locked_note: if locked { "Locked.".into() } else { String::new() },
        title: "output".into(),
        reason: String::new(),
        labels: Default::default(),
        cut: None,
        input: None,
        body: (!locked).then(|| DetailBody::Text(DetailText { label: "output".into(), text: text.into() })),
    })
}

fn seed_session(rows: &mut RowsState, item_id: &str, opens: bool, result_danger: bool) {
    let first = rows.select(Some("s1".into()));
    let tag = first.reads.iter().find_map(|r| if let Read::Rows { tag, .. } = r { Some(*tag) } else { None }).unwrap();
    let window = RowsWindow {
        rows: vec![TranscriptRowRecord { key: item_id.into(), r#type: "work".into(), item_id: item_id.into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: item_id.into(),
            revision: 1,
            sequence: 1,
            spec: Some(TranscriptRowSpec { opens, result_danger, ..Default::default() }),
            message: None,
        }],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    };
    let _ = rows.on_window("s1", tag, Ok(Box::new(window)));
}

#[test]
fn failed_tool_row_opens_by_default_and_toggles() {
    let mut rows = RowsState::default();
    seed_session(&mut rows, "fail-1", true, true);
    assert!(rows.tool_is_open("fail-1"));
    let _ = rows.toggle(&tool_toggle_key("fail-1"), true);
    assert!(!rows.tool_is_open("fail-1"));
    let _ = rows.toggle(&tool_toggle_key("fail-1"), true);
    assert!(rows.tool_is_open("fail-1"));
}

#[test]
fn not_stored_yet_retries_once_after_tail_read() {
    let mut rows = RowsState::default();
    seed_session(&mut rows, "live-1", true, false);
    assert_eq!(rows.request_detail("live-1", false), vec![Read::Detail { item_id: "live-1".into(), full: false }]);
    let err = RpcFailure { code: CODE_ITEM_NOT_FOUND.into() };
    let _ = rows.on_detail("s1", "live-1", false, Err(err));
    assert_eq!(rows.detail("live-1"), Some(&DetailState::NotStoredYet));

    // Tail read triggers exactly one retry.
    let step = rows.on_live("s1", Live::State);
    assert!(step.reads.contains(&Read::Detail { item_id: "live-1".into(), full: false }));
    let _ = rows.on_detail("s1", "live-1", false, Err(RpcFailure { code: CODE_ITEM_NOT_OPENABLE.into() }));
    assert_eq!(rows.detail("live-1"), Some(&DetailState::NotStoredYet));
}

#[test]
fn show_full_upgrades_loaded_preview() {
    let mut rows = RowsState::default();
    seed_session(&mut rows, "t1", true, false);
    assert_eq!(rows.request_detail("t1", false), vec![Read::Detail { item_id: "t1".into(), full: false }]);
    let _ = rows.on_detail("s1", "t1", false, Ok(sample_detail("t1", "short", false)));
    assert!(matches!(rows.detail("t1"), Some(DetailState::Loaded(_))));

    // Duplicate preview request is skipped.
    assert!(rows.request_detail("t1", false).is_empty());
    // Full request upgrades it.
    assert_eq!(rows.request_detail("t1", true), vec![Read::Detail { item_id: "t1".into(), full: true }]);
    let _ = rows.on_detail("s1", "t1", true, Ok(sample_detail("t1", "full text", false)));
    assert!(rows.request_detail("t1", true).is_empty());
}

#[test]
fn vault_lock_clears_cached_details() {
    let mut rows = RowsState::default();
    seed_session(&mut rows, "t1", true, false);
    let _ = rows.request_detail("t1", false);
    let _ = rows.on_detail("s1", "t1", false, Ok(sample_detail("t1", "secret", false)));
    assert_eq!(rows.detail_cache().len(), 1);

    let _ = rows.on_detail("s1", "t1", false, Ok(sample_detail("t1", "", true)));
    assert!(rows.locked());
    assert!(matches!(rows.detail("t1"), Some(DetailState::Loaded(d)) if d.content_locked));

    rows.clear_all_details();
    assert_eq!(rows.detail_cache().len(), 0);
}

#[test]
fn cache_evicts_oldest_over_entry_cap() {
    let mut cache = DetailCache::default();
    for i in 0..(MAX_DETAIL_ENTRIES + 5) {
        let id = format!("i{i}");
        assert!(cache.request(&id, false, false));
        let _ = cache.on_result(&id, false, Ok(sample_detail(&id, "ok", false)));
    }
    assert_eq!(cache.len(), MAX_DETAIL_ENTRIES);
    assert!(cache.state("i0").is_none());
    assert!(cache.state(&format!("i{}", MAX_DETAIL_ENTRIES + 4)).is_some());
}
