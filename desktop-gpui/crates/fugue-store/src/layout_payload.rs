//! The File and Memory part of the layout document (FUG-448), with the key names the Electron client wrote
//! (`layoutDocument.ts`), and how a document that is too long loses File tabs.
//!
//! Purpose: read a slot's payload defensively (the text may be hand-edited: every id is checked, every string and number
//! bounded, a bad tab dropped, a path never opened) and write it back.
//! Owner: the store layer. Callers: `layout_doc.rs`.

use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::grid_model::GridSnapshot;
use crate::grid_types::SlotKind;
use crate::layout_doc::is_session_id;
use crate::slot_payload::{is_path, is_root_name, is_schema, FileSlot, FileTab, SlotPayload, SqlChoice, MAX_FILE_TABS};

const KEY_SESSION: &str = "session_id";
const KEY_WORKSPACE: &str = "workspace_id";
const KEY_ROOT: &str = "root_name";
const KEY_FILES: &str = "files";
const KEY_ACTIVE_FILE: &str = "active_file";
const KEY_PATH: &str = "path";
const KEY_LINE: &str = "line";
const KEY_LINE_END: &str = "line_end";
const KEY_CARET: &str = "caret";
const KEY_SCROLL: &str = "scroll";
const KEY_SQL: &str = "sql";
const KEY_CONNECTION: &str = "connection_id";
const KEY_SCHEMA_NAME: &str = "schema";

fn text<'a>(map: &'a Map<String, Value>, key: &str, ok: fn(&str) -> bool) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str).filter(|t| ok(t))
}

/// A positive whole number that fits; a fraction is cut (Electron keeps the scroll offset as a float).
fn count(map: &Map<String, Value>, key: &str) -> Option<u32> {
    let n = map.get(key)?.as_f64()?;
    (n >= 1.0 && n <= f64::from(u32::MAX)).then_some(n as u32)
}

fn read_tab(raw: &Value) -> Option<FileTab> {
    let tab = raw.as_object()?;
    let sql = tab.get(KEY_SQL).and_then(Value::as_object).and_then(|sql| {
        let connection_id = text(sql, KEY_CONNECTION, is_session_id)?.to_owned();
        Some(SqlChoice { connection_id, schema: text(sql, KEY_SCHEMA_NAME, is_schema).unwrap_or_default().to_owned() })
    });
    Some(FileTab {
        path: text(tab, KEY_PATH, is_path)?.to_owned(),
        line: count(tab, KEY_LINE),
        line_end: count(tab, KEY_LINE_END),
        caret: count(tab, KEY_CARET),
        scroll: count(tab, KEY_SCROLL),
        sql,
    })
}

fn read_file(slot: &Map<String, Value>) -> Option<SlotPayload> {
    let session_id = text(slot, KEY_SESSION, is_session_id);
    // A session that is named but not well formed is not replaced by the workspace.
    if session_id.is_none() && slot.contains_key(KEY_SESSION) {
        return None;
    }
    let workspace_id = text(slot, KEY_WORKSPACE, is_session_id);
    let mut seen = HashSet::new();
    let raw = slot.get(KEY_FILES).and_then(Value::as_array)?;
    let tabs: Vec<FileTab> = raw.iter().take(MAX_FILE_TABS).filter_map(read_tab).filter(|t| seen.insert(t.path.clone())).collect();
    // The named tab, else the last one (Electron's rule).
    let named = slot.get(KEY_ACTIVE_FILE).and_then(Value::as_str).and_then(|path| tabs.iter().position(|t| t.path == path));
    let active = named.unwrap_or(tabs.len().saturating_sub(1));
    Some(SlotPayload::File(FileSlot {
        session_id: session_id.map(str::to_owned),
        workspace_id: workspace_id.map(str::to_owned),
        root_name: text(slot, KEY_ROOT, is_root_name).map(str::to_owned),
        tabs,
        active,
    }))
}

/// The payload of a slot of `kind`; None when the kind has none or what is written cannot be used.
pub(crate) fn read(slot: &Map<String, Value>, kind: SlotKind) -> Option<SlotPayload> {
    let payload = match kind {
        SlotKind::File => read_file(slot)?,
        SlotKind::Memory => SlotPayload::Memory { workspace_id: text(slot, KEY_WORKSPACE, is_session_id)?.to_owned() },
        _ => return None,
    };
    payload.is_usable().then_some(payload)
}

fn write_tab(tab: &FileTab) -> Value {
    let mut out = Map::new();
    out.insert(KEY_PATH.into(), json!(tab.path));
    for (key, value) in [(KEY_LINE, tab.line), (KEY_LINE_END, tab.line_end), (KEY_CARET, tab.caret), (KEY_SCROLL, tab.scroll)] {
        if let Some(n) = value.filter(|n| *n > 0) {
            out.insert(key.into(), json!(n));
        }
    }
    if let Some(sql) = &tab.sql {
        out.insert(KEY_SQL.into(), json!({ KEY_CONNECTION: sql.connection_id, KEY_SCHEMA_NAME: sql.schema }));
    }
    Value::Object(out)
}

/// Writes `payload` into `slot` with the tabs `keep` names. False, with nothing written, when it is unusable or no tab is kept.
pub(crate) fn write(slot: &mut Map<String, Value>, payload: &SlotPayload, keep: impl Fn(usize) -> bool) -> bool {
    if !payload.is_usable() {
        return false;
    }
    match payload {
        SlotPayload::Memory { workspace_id } => {
            slot.insert(KEY_WORKSPACE.into(), json!(workspace_id));
        }
        SlotPayload::File(file) => {
            let tabs: Vec<Value> = file.tabs.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, t)| write_tab(t)).collect();
            if tabs.is_empty() {
                return false;
            }
            for (key, value) in [(KEY_SESSION, &file.session_id), (KEY_WORKSPACE, &file.workspace_id), (KEY_ROOT, &file.root_name)] {
                if let Some(value) = value {
                    slot.insert(key.into(), json!(value));
                }
            }
            slot.insert(KEY_FILES.into(), Value::Array(tabs));
            if let Some(active) = file.tabs.get(file.active).filter(|_| keep(file.active)) {
                slot.insert(KEY_ACTIVE_FILE.into(), json!(active.path));
            }
        }
    }
    true
}

/// Every File tab of the grid as (slot in reading order, tab), the most wanted first: each slot's active tab (the short
/// paths first, so the most slots keep one), then the others, the newest of each slot before any older one.
pub(crate) fn tab_priority(snapshot: &GridSnapshot) -> Vec<(usize, usize)> {
    let mut ranked = Vec::new();
    for (at, row) in snapshot.columns.iter().flat_map(|c| &c.rows).enumerate() {
        let Some(SlotPayload::File(file)) = row.payload.as_deref() else { continue };
        let mut age = 0;
        for (tab, held) in file.tabs.iter().enumerate().rev() {
            if tab == file.active {
                ranked.push(((false, held.path.len()), (at, tab)));
            } else {
                ranked.push(((true, age), (at, tab)));
                age += 1;
            }
        }
    }
    ranked.sort();
    ranked.into_iter().map(|(_, key)| key).collect()
}

/// The document with the most tabs (of `all`) that is at most `max` bytes. `build(n)` keeps the `n` most wanted; more
/// tabs never make it shorter, so a binary search needs at most nine builds for the 120 tabs a grid can hold.
pub(crate) fn largest_fit(all: usize, max: usize, build: impl Fn(usize) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let fits = |n: usize| build(n).filter(|bytes| bytes.len() <= max);
    if let Some(whole) = fits(all) {
        return Some(whole);
    }
    let mut best = fits(0)?;
    let (mut low, mut high) = (0, all);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        match fits(middle) {
            Some(bytes) => (low, best) = (middle, bytes),
            None => high = middle,
        }
    }
    Some(best)
}

#[cfg(test)]
#[path = "layout_payload_tests.rs"]
mod tests;
