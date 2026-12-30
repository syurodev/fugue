//! The Memory slot and the Code module's state in the layout document: the round trip, the old File slot and the
//! size limit.

use super::*;
use crate::code_tabs::CodeTab;
use crate::grid_types::SlotKind;
use crate::layout_doc::{decode, encode, Decoded};
use crate::GridModel;
use fugue_hostlink::MAX_LAYOUT_WRITE_BYTES;
use serde_json::{json, Value};

fn restored(bytes: &[u8]) -> GridModel {
    match decode(bytes) {
        Decoded::Restored(r) => r.grid,
        other => panic!("not restored: {other:?}"),
    }
}

fn one_slot(slot: Value) -> (SlotKind, Option<SlotPayload>) {
    let doc = json!({"schema_version": 1, "columns": [{"slots": [slot]}]});
    let grid = restored(doc.to_string().as_bytes());
    let only = grid.slots()[0];
    (only.kind, grid.payload_in(only.id).cloned())
}

fn tab(path: &str) -> CodeTab {
    CodeTab { path: path.to_owned(), ..CodeTab::default() }
}

#[test]
fn a_memory_slot_round_trips_and_one_with_no_owner_is_empty() {
    let mut grid = GridModel::new();
    grid.open_payload(grid.active(), SlotPayload::Memory { workspace_id: "ws-1".into() });
    let back = restored(&encode(&grid, None).unwrap());
    assert_eq!(back.payload_in(back.slots()[0].id), Some(&SlotPayload::Memory { workspace_id: "ws-1".into() }));
    for slot in [json!({"kind": "memory"}), json!({"kind": "memory", "workspace_id": ""}), json!({"kind": "memory", "workspace_id": 4})] {
        assert_eq!(one_slot(slot), (SlotKind::Empty, None));
    }
}

#[test]
fn an_old_file_slot_is_the_code_slot_without_its_tabs() {
    let old = json!({"kind": "file", "session_id": "s", "active_file": "a", "files": [{"path": "a", "caret": 3}]});
    assert_eq!(one_slot(old), (SlotKind::Code, None));
    assert_eq!(one_slot(json!({"kind": "code"})), (SlotKind::Code, None));
}

#[test]
fn open_files_are_saved_whether_or_not_the_slot_is_open() {
    let mut grid = GridModel::new();
    grid.code_mut().open("w1", CodeTab { line: Some(4), ..tab("src/a.rs") });
    let back = restored(&encode(&grid, None).unwrap());
    assert!(back.code() == grid.code());
    assert_eq!(back.slots()[0].kind, SlotKind::Session);
    assert!(restored(&encode(&GridModel::new(), None).unwrap()).code().shown().is_none());
}

#[test]
fn a_document_over_the_limit_gives_up_files_and_keeps_the_grid_and_the_file_in_view() {
    let mut grid = GridModel::new();
    grid.open_kind(grid.active(), SlotKind::Code);
    for workspace in 0..4 {
        for file in 0..20 {
            grid.code_mut().open(&format!("w{workspace}"), tab(&format!("{}/{file}", "d".repeat(600))));
        }
    }
    let bytes = encode(&grid, None).unwrap();
    assert!(bytes.len() <= MAX_LAYOUT_WRITE_BYTES);
    assert!(bytes.len() > MAX_LAYOUT_WRITE_BYTES / 2, "{}", bytes.len());
    let back = restored(&bytes);
    assert_eq!(back.slots()[0].kind, SlotKind::Code);
    assert_eq!(back.code().shown(), Some("w3"));
    assert_eq!(back.code().active().map(|(_, tab)| tab.path.clone()), grid.code().active().map(|(_, tab)| tab.path.clone()));
}
