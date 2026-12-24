//! File and Memory slots in the layout document: the round trip, hostile input and the size limit.

use super::*;
use crate::grid_types::{Opened, SlotId, Split};
use crate::layout_doc::{decode, encode, Decoded};
use crate::GridModel;
use fugue_hostlink::MAX_LAYOUT_WRITE_BYTES;

fn tab(path: &str) -> FileTab {
    FileTab { path: path.to_owned(), ..Default::default() }
}

fn file(session: &str, tabs: Vec<FileTab>, active: usize) -> SlotPayload {
    SlotPayload::File(FileSlot { session_id: Some(session.to_owned()), tabs, active, ..Default::default() })
}

fn restored(bytes: &[u8]) -> GridModel {
    match decode(bytes) {
        Decoded::Restored(r) => r.grid,
        other => panic!("not restored: {other:?}"),
    }
}

/// Three columns of two rows.
fn six_slots() -> (GridModel, Vec<SlotId>) {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Right).unwrap();
    let third = grid.split(second, Split::Right).unwrap();
    for top in [first, second, third] {
        grid.split(top, Split::Down).unwrap();
    }
    let ids = grid.slots().iter().map(|s| s.id).collect();
    (grid, ids)
}

fn document(grid: &GridModel) -> Value {
    serde_json::from_slice(&encode(grid, None).unwrap()).unwrap()
}

#[test]
fn file_and_memory_slots_round_trip_with_electrons_keys() {
    let (mut grid, ids) = six_slots();
    let full = FileTab {
        path: "src/main.rs".into(),
        line: Some(3),
        line_end: Some(9),
        caret: Some(40),
        scroll: Some(120),
        sql: Some(SqlChoice { connection_id: "conn-1".into(), schema: "public".into() }),
    };
    grid.open_payload(ids[0], file("sess-1", vec![full.clone(), tab("b.rs")], 0));
    let sql = SlotPayload::File(FileSlot {
        workspace_id: Some("ws-1".into()),
        root_name: Some("repo".into()),
        tabs: vec![tab("q.sql")],
        ..Default::default()
    });
    grid.open_payload(ids[1], sql.clone());
    grid.open_payload(ids[2], SlotPayload::Memory { workspace_id: "ws-1".into() });
    grid.open_kind(ids[3], SlotKind::ArgoCd);
    grid.open_kind(ids[4], SlotKind::Tasks);
    grid.open_kind(ids[5], SlotKind::Workitems);
    let doc = document(&grid);
    assert_eq!(
        doc["columns"][0]["slots"][0],
        json!({"kind": "file", "session_id": "sess-1", "active_file": "src/main.rs", "files": [
            {"path": "src/main.rs", "line": 3, "line_end": 9, "caret": 40, "scroll": 120,
             "sql": {"connection_id": "conn-1", "schema": "public"}},
            {"path": "b.rs"}]})
    );
    assert_eq!(doc["columns"][1]["slots"][0], json!({"kind": "memory", "workspace_id": "ws-1"}));
    assert_eq!(doc["columns"][1]["slots"][1], json!({"kind": "argocd"}));
    let back = restored(&encode(&grid, None).unwrap());
    let payloads = |g: &GridModel| g.slots().iter().map(|s| (s.kind, g.payload_in(s.id).cloned())).collect::<Vec<_>>();
    assert_eq!(payloads(&back), payloads(&grid));
}

#[test]
fn every_kind_with_no_payload_round_trips() {
    for kind in [SlotKind::Tasks, SlotKind::Workitems, SlotKind::Ssh, SlotKind::Api, SlotKind::Database, SlotKind::ArgoCd] {
        let mut grid = GridModel::new();
        assert!(matches!(grid.open_kind(grid.active(), kind), Opened::Opened(_)));
        assert_eq!(restored(&encode(&grid, None).unwrap()).slots()[0].kind, kind);
    }
}

fn one_slot(slot: Value) -> (SlotKind, Option<SlotPayload>) {
    let doc = json!({"schema_version": 1, "columns": [{"slots": [slot]}]});
    let grid = restored(doc.to_string().as_bytes());
    let only = grid.slots()[0];
    (only.kind, grid.payload_in(only.id).cloned())
}

#[test]
fn a_slot_with_no_owner_or_no_tab_is_empty() {
    let files = json!([{"path": "a"}]);
    for slot in [
        json!({"kind": "file", "files": files}),
        json!({"kind": "file", "session_id": "s"}),
        json!({"kind": "file", "session_id": "s", "files": []}),
        json!({"kind": "file", "session_id": "s", "files": "a"}),
        json!({"kind": "file", "session_id": "s", "files": [{"path": ""}, {"path": "a\u{0}b"}, {"path": 1}, 7]}),
        json!({"kind": "file", "session_id": "s", "files": [{"path": "p".repeat(4097)}]}),
        // A named session that is not well formed is not replaced by the workspace.
        json!({"kind": "file", "session_id": "a b", "workspace_id": "w", "files": files}),
        json!({"kind": "file", "session_id": 5, "workspace_id": "w", "files": files}),
        json!({"kind": "file", "workspace_id": "a/b", "files": files}),
        json!({"kind": "memory"}),
        json!({"kind": "memory", "workspace_id": ""}),
        json!({"kind": "memory", "workspace_id": "x".repeat(129)}),
    ] {
        assert_eq!(one_slot(slot.clone()), (SlotKind::Empty, None), "{slot}");
    }
}

#[test]
fn a_bad_tab_or_value_is_dropped_and_the_rest_kept() {
    let slot = json!({"kind": "file", "session_id": "s", "workspace_id": "no good", "root_name": "r".repeat(257),
        "active_file": "gone", "files": [
            {"path": "a", "line": -1, "line_end": 1e300, "caret": "9", "scroll": 12.7, "sql": {"connection_id": "a b"}},
            {"path": "a\nb"},
            {"path": "a"},
            {"path": "b", "line": 0, "sql": {"connection_id": "c", "schema": "s".repeat(513)}}]});
    let (kind, payload) = one_slot(slot);
    let b = FileTab { sql: Some(SqlChoice { connection_id: "c".into(), schema: String::new() }), ..tab("b") };
    let want = file("s", vec![FileTab { scroll: Some(12), ..tab("a") }, b], 1);
    assert_eq!((kind, payload), (SlotKind::File, Some(want)));
}

#[test]
fn only_twenty_tabs_are_read_and_one_slot_per_owner_is_kept() {
    let files: Vec<Value> = (0..25).map(|i| json!({"path": format!("f{i}")})).collect();
    let (_, payload) = one_slot(json!({"kind": "file", "session_id": "s", "files": files}));
    let Some(SlotPayload::File(read)) = payload else { panic!("no file") };
    assert_eq!((read.tabs.len(), read.active), (MAX_FILE_TABS, MAX_FILE_TABS - 1));
    let memory = json!({"kind": "memory", "workspace_id": "w"});
    let doc = json!({"schema_version": 1, "columns": [{"slots": [memory, memory]}]});
    let grid = restored(doc.to_string().as_bytes());
    let kinds: Vec<_> = grid.slots().iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [SlotKind::Memory, SlotKind::Empty]);
}

/// Six File slots of twenty tabs, every path `bytes` long, tab 7 of each active.
fn full_grid(bytes: usize) -> GridModel {
    let (mut grid, ids) = six_slots();
    for (at, id) in ids.into_iter().enumerate() {
        let tabs = (0..MAX_FILE_TABS).map(|i| tab(&format!("{at}/{i:02}/{}", "p".repeat(bytes - 5)))).collect();
        assert_eq!(grid.open_payload(id, file(&format!("s{at}"), tabs, 7)), Opened::Opened(id));
    }
    grid
}

fn held(grid: &GridModel) -> Vec<(usize, Option<String>)> {
    grid.slots()
        .iter()
        .map(|s| match grid.payload_in(s.id) {
            Some(SlotPayload::File(f)) => (f.tabs.len(), f.tabs.get(f.active).map(|t| t.path.chars().take(5).collect())),
            _ => (0, None),
        })
        .collect()
}

#[test]
fn a_document_at_the_limit_loses_old_tabs_and_keeps_every_active_one() {
    let back = restored(&encode(&full_grid(400), None).unwrap());
    let bytes = encode(&full_grid(400), None).unwrap().len();
    assert!(bytes <= MAX_LAYOUT_WRITE_BYTES, "{bytes}");
    // Full to within one tab of the limit.
    assert!(bytes > MAX_LAYOUT_WRITE_BYTES - 500, "{bytes}");
    for (at, (tabs, active)) in held(&back).into_iter().enumerate() {
        assert!((1..MAX_FILE_TABS).contains(&tabs), "{tabs}");
        assert_eq!(active, Some(format!("{at}/07/")));
    }
    // The newest of the other tabs stays and the oldest goes.
    let Some(SlotPayload::File(first)) = back.payload_in(back.slots()[0].id) else { panic!("no file") };
    assert!(first.tabs.iter().any(|t| t.path.starts_with("0/19/")));
    assert!(!first.tabs.iter().any(|t| t.path.starts_with("0/00/")));
}

#[test]
fn paths_too_long_for_every_active_tab_empty_some_slots_and_keep_the_grid() {
    let grid = full_grid(4096);
    let bytes = encode(&grid, Some("general")).unwrap();
    assert!(bytes.len() <= MAX_LAYOUT_WRITE_BYTES, "{}", bytes.len());
    let back = restored(&bytes);
    assert_eq!((back.columns().len(), back.slots().len()), (3, 6));
    let kept = held(&back).iter().filter(|(tabs, _)| *tabs > 0).count();
    assert!((1..6).contains(&kept), "{kept}");
    for slot in back.slots() {
        assert!(matches!(slot.kind, SlotKind::File | SlotKind::Empty));
    }
}

#[test]
fn a_document_that_fits_keeps_every_tab() {
    let back = restored(&encode(&full_grid(20), None).unwrap());
    assert!(held(&back).iter().all(|(tabs, _)| *tabs == MAX_FILE_TABS));
}

#[test]
fn the_largest_fit_is_found_with_few_builds() {
    let builds = std::cell::Cell::new(0);
    let fit = largest_fit(120, 57, |n| {
        builds.set(builds.get() + 1);
        Some(vec![0; n])
    });
    assert_eq!(fit.map(|b| b.len()), Some(57));
    assert!(builds.get() <= 9, "{}", builds.get());
    assert_eq!(largest_fit(4, 3, |n| Some(vec![0; n + 5])), None);
}
