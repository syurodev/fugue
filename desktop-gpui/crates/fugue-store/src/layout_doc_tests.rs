//! The layout document: the round trip, the forgiving read, the defensive read and the size bound.

use super::*;
use crate::grid_types::{Preset, Split};

fn grid_with(names: &[&str]) -> GridModel {
    let mut grid = GridModel::new();
    for (i, name) in names.iter().enumerate() {
        if i == 0 {
            let slot = grid.active();
            assert!(grid.set_session(slot, name));
        } else {
            grid.place_session(name, crate::grid_types::SessionOpening::Beside);
        }
    }
    grid
}

fn restored(bytes: &[u8]) -> Restored {
    match decode(bytes) {
        Decoded::Restored(r) => *r,
        other => panic!("not restored: {other:?}"),
    }
}

fn is_default(decoded: &Decoded) -> bool {
    matches!(decoded, Decoded::Default)
}

#[test]
fn a_grid_round_trips_through_its_document() {
    let mut grid = grid_with(&["sess-a", "sess-b"]);
    let inbox = grid.slots()[1].id;
    grid.open_kind(inbox, SlotKind::Inbox);
    let below = grid.split(grid.slots()[0].id, Split::Down).unwrap();
    grid.open_kind(below, SlotKind::Accounts);
    grid.resize_columns(0, 0.8);
    grid.resize_rows(0, 0, 0.7);
    grid.toggle_maximize(inbox);
    let bytes = encode(&grid, Some("workspaces")).unwrap();
    let back = restored(&bytes);
    assert_eq!(back.settings_pane.as_deref(), Some("workspaces"));
    let (a, b) = (grid.snapshot(), back.grid.snapshot());
    assert_eq!((a.active, a.maximized), (b.active, b.maximized));
    let shape = |s: &GridSnapshot| {
        s.columns.iter().map(|c| c.rows.iter().map(|r| (r.kind, r.session.clone())).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    assert_eq!(shape(&a), shape(&b));
    for (x, y) in a.columns.iter().zip(&b.columns) {
        assert!((x.weight - y.weight).abs() < 0.01, "{} {}", x.weight, y.weight);
        for (p, q) in x.rows.iter().zip(&y.rows) {
            assert!((p.weight - q.weight).abs() < 0.01);
        }
    }
    assert_eq!(back.grid.is_consistent(), Ok(()));
}

#[test]
fn a_subagents_slot_is_not_persisted_and_an_old_one_reads_as_empty() {
    let mut grid = grid_with(&["sess-a"]);
    grid.open_beside_active(SlotKind::Subagents);
    let bytes = encode(&grid, None).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["columns"].as_array().map(Vec::len), Some(1));
    assert_eq!(restored(&bytes).grid.slots().len(), 1);
    let raw = br#"{"schema_version":1,"columns":[{"slots":[{"kind":"subagents"}]}]}"#;
    assert_eq!(restored(raw).grid.slots()[0].kind, SlotKind::Empty);
}

#[test]
fn a_draft_session_is_saved_as_an_empty_slot() {
    let mut grid = GridModel::new();
    grid.clear_session(grid.active());
    let doc: Value = serde_json::from_slice(&encode(&grid, None).unwrap()).unwrap();
    assert_eq!(doc["columns"][0]["slots"][0], json!({"kind": "empty"}));
    assert_eq!(restored(&encode(&grid, None).unwrap()).grid.slots()[0].kind, SlotKind::Empty);
}

#[test]
fn the_document_holds_kinds_and_ids_and_nothing_else() {
    let grid = grid_with(&["sess-a"]);
    let doc: Value = serde_json::from_slice(&encode(&grid, Some("general")).unwrap()).unwrap();
    let mut keys: Vec<&str> = doc.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["active", "columns", "maximized", "schema_version", "settings_pane"]);
    let slot = doc["columns"][0]["slots"][0].as_object().unwrap();
    let mut slot_keys: Vec<&str> = slot.keys().map(String::as_str).collect();
    slot_keys.sort_unstable();
    assert_eq!(slot_keys, ["kind", "session_id"]);
}

#[test]
fn a_session_id_that_is_not_well_formed_is_not_saved() {
    let mut grid = GridModel::new();
    grid.set_session(grid.active(), "has space/and\nnewline");
    let doc: Value = serde_json::from_slice(&encode(&grid, None).unwrap()).unwrap();
    assert_eq!(doc["columns"][0]["slots"][0], json!({"kind": "empty"}));
}

#[test]
fn reading_is_forgiving_text_that_is_not_a_layout_gives_the_default() {
    for bytes in [
        &b""[..],
        b"   ",
        b"not json",
        b"[1,2]",
        b"42",
        b"null",
        br#"{"columns":[]}"#,
        br#"{"schema_version":"1","columns":[{"slots":[{"kind":"empty"}]}]}"#,
        br#"{"schema_version":1.5,"columns":[{"slots":[{"kind":"empty"}]}]}"#,
        br#"{"schema_version":0,"columns":[{"slots":[{"kind":"empty"}]}]}"#,
        br#"{"schema_version":-1,"columns":[{"slots":[{"kind":"empty"}]}]}"#,
        br#"{"schema_version":1}"#,
        br#"{"schema_version":1,"columns":[]}"#,
        br#"{"schema_version":1,"columns":[{"slots":[]}]}"#,
        br#"{"schema_version":1,"columns":[{"slots":"x"}]}"#,
        br#"{"schema_version":1,"columns":["x"]}"#,
        br#"{"schema_version":1,"columns":[{"slots":[7]}]}"#,
    ] {
        assert!(is_default(&decode(bytes)), "{}", String::from_utf8_lossy(bytes));
    }
}

#[test]
fn a_newer_schema_is_reported_and_not_read() {
    assert!(matches!(decode(br#"{"schema_version":2,"columns":[{"slots":[{"kind":"empty"}]}]}"#), Decoded::HigherSchema));
}

#[test]
fn reading_is_defensive_numbers_are_clamped_and_bad_slots_dropped() {
    let doc = br#"{"schema_version":1,
        "columns":[
          {"weight":-3,"slots":[{"kind":"session","session_id":"a"},{"kind":"session","session_id":"a"},{"kind":"empty"}]},
          {"weight":1e30,"slots":[{"kind":"settings"},{"kind":"inbox","height_weight":0.0001},{"kind":"empty"}]},
          {"weight":2,"slots":[{"kind":"inbox"}]},
          {"weight":1,"slots":[{"kind":"vault"}]},
          {"weight":1,"slots":[{"kind":"accounts"}]}],
        "active":99,"maximized":-1}"#;
    let r = restored(doc);
    let grid = &r.grid;
    assert_eq!(grid.is_consistent(), Ok(()));
    assert_eq!((grid.columns().len(), grid.columns()[0].rows.len()), (3, 2));
    // The duplicate session and the Inbox seen twice are empty; the unknown kind is empty.
    let kinds: Vec<_> = grid.slots().iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [SlotKind::Session, SlotKind::Empty, SlotKind::Empty, SlotKind::Inbox, SlotKind::Empty]);
    assert_eq!((grid.active(), grid.maximized()), (grid.slots()[0].id, None));
    let total: f32 = grid.columns().iter().map(|c| c.weight).sum();
    assert!(grid.columns().iter().all(|c| c.weight >= crate::grid_types::MIN_SHARE * total - 1e-4));
}

#[test]
fn a_session_id_with_the_wrong_charset_or_length_is_dropped() {
    let long = "a".repeat(MAX_SESSION_ID_BYTES + 1);
    for bad in ["", "a b", "a/b", "é", "a\"b", long.as_str()] {
        let doc = json!({"schema_version": 1, "columns": [{"slots": [{"kind": "session", "session_id": bad}]}]});
        let r = restored(doc.to_string().as_bytes());
        assert_eq!(r.grid.slots()[0].kind, SlotKind::Empty, "{bad:?}");
        assert!(r.grid.shown_sessions().is_empty());
    }
    let at = "a".repeat(MAX_SESSION_ID_BYTES);
    let doc = json!({"schema_version": 1, "columns": [{"slots": [{"kind": "session", "session_id": at}]}]});
    assert_eq!(restored(doc.to_string().as_bytes()).grid.shown_sessions(), vec![at]);
}

#[test]
fn a_pane_key_that_is_not_a_plain_word_is_ignored() {
    for bad in ["General", "a b", "", &"x".repeat(33)] {
        let doc = json!({"schema_version": 1, "columns": [{"slots": [{"kind": "empty"}]}], "settings_pane": bad});
        assert_eq!(restored(doc.to_string().as_bytes()).settings_pane, None, "{bad:?}");
    }
}

#[test]
fn the_sidebar_width_round_trips_and_is_kept_in_range() {
    let bytes = encode_snapshot(&GridModel::new().snapshot(), None, Some(320.0)).unwrap();
    assert_eq!(restored(&bytes).sidebar_width, Some(320.0));
    let read = |width: serde_json::Value| {
        let doc = json!({"schema_version": 1, "columns": [{"slots": [{"kind": "empty"}]}], "sidebar_width": width});
        restored(doc.to_string().as_bytes()).sidebar_width
    };
    assert_eq!(read(json!(50)), Some(SIDEBAR_WIDTH_MIN));
    assert_eq!(read(json!(5000)), Some(SIDEBAR_WIDTH_MAX));
    for bad in [json!("wide"), json!(null), json!([300])] {
        assert_eq!(read(bad.clone()), None, "{bad:?}");
    }
    assert_eq!(restored(&encode(&GridModel::new(), None).unwrap()).sidebar_width, None);
}

#[test]
fn an_electron_document_with_extra_keys_is_read() {
    let doc = br#"{"schema_version":1,"columns":[{"weight":1,"slots":[{"kind":"session","session_id":"abc","workspace_id":"w"}]},
        {"weight":1,"slots":[{"kind":"settings"}]}],"active":0,"maximized":null,"sidebar":{"fold_open":["x"]},"sidebar_width":300}"#;
    let r = restored(doc);
    assert_eq!(r.grid.shown_sessions(), vec!["abc".to_owned()]);
    assert_eq!(r.grid.slots()[1].kind, SlotKind::Empty);
}

#[test]
fn the_largest_grid_fits_the_write_limit() {
    // Three columns of two rows, every slot a Session with the longest id, unequal weights, a maximized slot and a pane.
    let id = |n: usize| format!("{n}{}", "x".repeat(MAX_SESSION_ID_BYTES - 1));
    let rows = |n: usize| {
        vec![
            RowSnapshot { weight: 1.1234567, kind: SlotKind::Session, session: Some(id(n)), payload: None },
            RowSnapshot { weight: 0.8765433, kind: SlotKind::Session, session: Some(id(n + 1)), payload: None },
        ]
    };
    let columns = (0..3).map(|i| ColumnSnapshot { weight: 0.9876543 + i as f32 * 0.0123, rows: rows(i * 2) }).collect();
    let grid =
        GridModel::restore(GridSnapshot { columns, active: 5, maximized: Some(5), code: Default::default(), database_workspace: None })
            .unwrap();
    assert_eq!(grid.shown_sessions().len(), 6);
    let bytes = encode(&grid, Some(&"p".repeat(MAX_PANE_KEY_BYTES))).unwrap();
    assert!(bytes.len() <= MAX_LAYOUT_WRITE_BYTES, "{}", bytes.len());
    // Comfortably under it: the limit is not a hair above the worst case.
    assert!(bytes.len() * 10 < MAX_LAYOUT_WRITE_BYTES * 9, "{}", bytes.len());
    assert_eq!(restored(&bytes).grid.shown_sessions().len(), 6);
}

#[test]
fn a_preset_layout_round_trips() {
    let mut grid = grid_with(&["a", "b"]);
    grid.apply_preset(Preset::TwoByTwo);
    let back = restored(&encode(&grid, None).unwrap()).grid;
    assert_eq!(back.columns().len(), 2);
    assert_eq!(back.shown_sessions(), grid.shown_sessions());
}

#[test]
fn the_database_slots_workspace_is_saved_and_a_bad_one_is_not() {
    let mut grid = grid_with(&["sess-a"]);
    grid.open_beside_active(SlotKind::Database);
    grid.set_database_workspace("ws-2");
    assert_eq!(restored(&encode(&grid, None).unwrap()).grid.database_workspace(), Some("ws-2"));
    // Closing the slot keeps it: the next opening from nowhere goes back there.
    grid.close(grid.active());
    assert_eq!(restored(&encode(&grid, None).unwrap()).grid.database_workspace(), Some("ws-2"));
    grid.set_database_workspace("not an id");
    assert_eq!(restored(&encode(&grid, None).unwrap()).grid.database_workspace(), None);
    let raw = br#"{"schema_version":1,"columns":[{"slots":[{"kind":"database"}]}],"database_workspace":"a b"}"#;
    assert_eq!(restored(raw).grid.database_workspace(), None);
}
