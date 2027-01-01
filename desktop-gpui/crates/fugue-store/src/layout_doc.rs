//! The window's layout as the document the host stores (FUG-436): versioned JSON that holds kinds, object ids and, for the
//! Code module, the paths of the files open in each workspace with their lines and scroll (FUG-496). Never a title, a transcript, a composer text,
//! a file's content or a secret. The document and the paths are never printed. The shape follows the one the Electron client wrote
//! (`desktop/src/renderer/frame/layoutDocument.ts`), so a layout saved by either is read by this one.
//!
//! Writing: `encode` turns a grid into the document. A new-session draft is saved as an empty slot, a session id that is
//! not well formed is left out. The open files hold themselves inside their share of `MAX_LAYOUT_WRITE_BYTES`
//! (`code_tabs.rs`), so the grid itself is always saved.
//! Reading is forgiving and defensive: the text comes from disk through the host and may be stale or hand-edited. A
//! document that is not JSON, is not an object, has no readable schema, or lists no slot gives the default layout; a
//! newer schema is reported so it is left alone; everything else is clamped by `GridModel::restore`.
//! A column whose `slots` list is empty is dropped by `GridModel::restore`, which shifts the flat `active` and `maximized` indexes of the slots
//! after it (a document this client wrote never has one; a hand-edited one gets the nearest valid slot).
//! What a Memory slot holds is read and written by `layout_payload.rs`, the Code module's state by `code_tabs.rs`; a path read
//! here is only text, never opened.
//! Owner: the store layer. Callers: `layout.rs`.

use std::sync::Arc;

use fugue_hostlink::MAX_LAYOUT_WRITE_BYTES;
use serde_json::{json, Map, Value};

use crate::code_tabs::CodeState;
use crate::grid_model::{ColumnSnapshot, GridSnapshot, RowSnapshot};
use crate::grid_types::{SlotKind, MAX_COLUMNS, MAX_ROWS};
use crate::layout_payload;
use crate::GridModel;

/// The narrowest and widest sidebar a user can choose, in design pixels, as the Electron client had them.
pub const SIDEBAR_WIDTH_MIN: f32 = 200.0;
pub const SIDEBAR_WIDTH_MAX: f32 = 480.0;

/// The schema this client reads and writes.
pub const SCHEMA_VERSION: u64 = 1;
/// A session id is opaque to the app: the host makes UUIDs, and nothing longer or outside this charset is saved or restored.
/// `:` is allowed so an opaque id that a vendor namespaces with a prefix (`vendor:id`) is not refused.
pub const MAX_SESSION_ID_BYTES: usize = 128;
/// The longest key of a Settings pane in the document.
const MAX_PANE_KEY_BYTES: usize = 32;

const KEY_SCHEMA: &str = "schema_version";
const KEY_COLUMNS: &str = "columns";
const KEY_SLOTS: &str = "slots";
const KEY_WEIGHT: &str = "weight";
const KEY_HEIGHT: &str = "height_weight";
const KEY_KIND: &str = "kind";
const KEY_SESSION: &str = "session_id";
const KEY_ACTIVE: &str = "active";
const KEY_MAXIMIZED: &str = "maximized";
const KEY_PANE: &str = "settings_pane";
const KEY_SIDEBAR: &str = "sidebar_width";
const KEY_CODE: &str = "code";
const KEY_DATABASE_WORKSPACE: &str = "database_workspace";

/// A grid and the Settings pane read from a document.
#[derive(Debug)]
pub struct Restored {
    pub grid: GridModel,
    /// The key of the last Settings pane, when the document names a well-formed one; the settings module knows which keys are panes.
    pub settings_pane: Option<String>,
    /// The width the user gave the sidebar, inside the limits; `None` leaves the default.
    pub sidebar_width: Option<f32>,
}

/// What a stored document says to this client.
#[derive(Debug)]
pub enum Decoded {
    Restored(Box<Restored>),
    /// Nothing usable: not stored, unreadable, or not a layout this client can read. The default layout stands.
    Default,
    /// Saved by a newer client: shown as the default and never overwritten.
    HigherSchema,
}

/// True for an id of 1 to `MAX_SESSION_ID_BYTES` ASCII letters, digits and `-_.:`.
pub fn is_session_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_SESSION_ID_BYTES
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn pane_key(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_PANE_KEY_BYTES && text.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

fn kind_name(kind: SlotKind) -> &'static str {
    match kind {
        SlotKind::Session => "session",
        SlotKind::Inbox => "inbox",
        SlotKind::Accounts => "accounts",
        SlotKind::Vault => "vault",
        // Subagents slot is intentionally NOT persisted in the layout (matches Electron, FUG-555).
        SlotKind::Subagents | SlotKind::Empty => "empty",
        SlotKind::Code => "code",
        SlotKind::Tasks => "tasks",
        SlotKind::Workitems => "workitems",
        SlotKind::Memory => "memory",
        SlotKind::Ssh => "ssh",
        SlotKind::Api => "api",
        SlotKind::Database => "database",
        SlotKind::ArgoCd => "argocd",
    }
}

/// A kind this client saves; every other name (the Electron client's `settings` and `subagents` included) reads as an
/// empty slot. A kind with no view in this version is kept, so it survives a save.
fn kind_of(name: &str) -> SlotKind {
    // What this slot was called when it held one session's files (FUG-448). Their tabs are not read.
    let name = if name == "file" { "code" } else { name };
    [
        SlotKind::Session,
        SlotKind::Inbox,
        SlotKind::Accounts,
        SlotKind::Vault,
        SlotKind::Code,
        SlotKind::Tasks,
        SlotKind::Workitems,
        SlotKind::Memory,
        SlotKind::Ssh,
        SlotKind::Api,
        SlotKind::Database,
        SlotKind::ArgoCd,
    ]
    .into_iter()
    .find(|k| kind_name(*k) == name)
    .unwrap_or(SlotKind::Empty)
}

/// A weight with three decimals, so the document stays small and a round trip is stable.
fn weight(w: f32) -> f64 {
    (f64::from(w) * 1000.0).round() / 1000.0
}

/// The document of `grid` (the tests' entry point; the store encodes the snapshot it holds), with the Settings pane when one was chosen.
#[cfg(test)]
pub fn encode(grid: &GridModel, settings_pane: Option<&str>) -> Option<Vec<u8>> {
    encode_snapshot(&grid.snapshot(), settings_pane, None)
}

/// `encode` for a grid already taken as data. A write replaces the whole stored document, so a key only another client wrote
/// (the Electron client's `sidebar` and a Session slot's `workspace_id`) is not kept; Electron is frozen.
/// The Code module's state holds itself inside its share of the limit (`code_tabs.rs`), so the document is built once;
/// None only when it would not fit without that state, which the few short slots cannot reach.
pub(crate) fn encode_snapshot(snapshot: &GridSnapshot, settings_pane: Option<&str>, sidebar_width: Option<f32>) -> Option<Vec<u8>> {
    let snapshot = &snapshot.without_runs();
    let fits = |bytes: &Vec<u8>| bytes.len() <= MAX_LAYOUT_WRITE_BYTES;
    document(snapshot, &snapshot.code, settings_pane, sidebar_width)
        .filter(fits)
        .or_else(|| document(snapshot, &CodeState::default(), settings_pane, sidebar_width).filter(fits))
}

fn document(snapshot: &GridSnapshot, code: &CodeState, settings_pane: Option<&str>, sidebar_width: Option<f32>) -> Option<Vec<u8>> {
    let columns: Vec<Value> = snapshot
        .columns
        .iter()
        .map(|column| {
            let slots: Vec<Value> = column
                .rows
                .iter()
                .map(|row| {
                    let mut slot = Map::new();
                    let session = row.session.as_deref().filter(|id| is_session_id(id));
                    // A session that cannot be saved leaves an empty slot, not a Session slot with nothing in it.
                    let kind = if row.kind == SlotKind::Session && session.is_none() { SlotKind::Empty } else { row.kind };
                    if let (SlotKind::Session, Some(id)) = (kind, session) {
                        slot.insert(KEY_SESSION.into(), json!(id));
                    }
                    // A slot that needs a payload and has none is an empty slot.
                    let written = row.payload.as_deref().filter(|p| p.kind() == kind);
                    let written = written.is_some_and(|p| layout_payload::write(&mut slot, p));
                    let kind = if kind.needs_payload() && !written { SlotKind::Empty } else { kind };
                    slot.insert(KEY_KIND.into(), json!(kind_name(kind)));
                    // Rows weigh 1 each when equal; a lone row has no height to split.
                    let height = weight(row.weight);
                    if column.rows.len() > 1 && (height - 1.0).abs() > f64::EPSILON {
                        slot.insert(KEY_HEIGHT.into(), json!(height));
                    }
                    Value::Object(slot)
                })
                .collect();
            json!({ KEY_WEIGHT: weight(column.weight), KEY_SLOTS: slots })
        })
        .collect();
    let mut doc = Map::new();
    doc.insert(KEY_SCHEMA.into(), json!(SCHEMA_VERSION));
    doc.insert(KEY_COLUMNS.into(), Value::Array(columns));
    doc.insert(KEY_ACTIVE.into(), json!(snapshot.active));
    doc.insert(KEY_MAXIMIZED.into(), snapshot.maximized.map_or(Value::Null, |i| json!(i)));
    if let Some(pane) = settings_pane.filter(|p| pane_key(p)) {
        doc.insert(KEY_PANE.into(), json!(pane));
    }
    if let Some(width) = sidebar_width {
        // Whole pixels, as the Electron client wrote it.
        doc.insert(KEY_SIDEBAR.into(), json!(width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX).round() as u32));
    }
    // An opaque id of the host, held to the same shape as a session's.
    if let Some(id) = snapshot.database_workspace.as_deref().filter(|id| is_session_id(id)) {
        doc.insert(KEY_DATABASE_WORKSPACE.into(), json!(id));
    }
    if let Some(code) = code.to_value() {
        doc.insert(KEY_CODE.into(), code);
    }
    serde_json::to_vec(&Value::Object(doc)).ok()
}

/// A usable positive number, else 1 (equal share; `GridModel::restore` then fixes the shares).
fn share(value: Option<&Value>) -> f32 {
    value.and_then(Value::as_f64).filter(|w| w.is_finite() && *w > 0.0 && *w < 1e6).map_or(1.0, |w| w as f32)
}

fn index(value: Option<&Value>) -> Option<usize> {
    value.and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok())
}

/// One slot: None when it is not an object (the document is then not a layout). An unknown or missing kind is an empty slot;
/// an id that is not well formed is no id.
fn read_slot(raw: &Value, rows_in_column: usize) -> Option<RowSnapshot> {
    let slot = raw.as_object()?;
    let kind = slot.get(KEY_KIND).and_then(Value::as_str).map_or(SlotKind::Empty, kind_of);
    let session = slot.get(KEY_SESSION).and_then(Value::as_str).filter(|id| is_session_id(id)).map(str::to_owned);
    let height = if rows_in_column > 1 { share(slot.get(KEY_HEIGHT)) } else { 1.0 };
    let payload = layout_payload::read(slot, kind).map(Arc::new);
    Some(RowSnapshot { weight: height, kind, session, payload })
}

fn read_snapshot(doc: &Map<String, Value>) -> Option<GridSnapshot> {
    let mut columns = Vec::new();
    for raw in doc.get(KEY_COLUMNS)?.as_array()?.iter().take(MAX_COLUMNS) {
        let column = raw.as_object()?;
        let raw_slots = column.get(KEY_SLOTS)?.as_array()?;
        let kept = raw_slots.len().min(MAX_ROWS);
        let rows = raw_slots.iter().take(MAX_ROWS).map(|slot| read_slot(slot, kept)).collect::<Option<Vec<_>>>()?;
        columns.push(ColumnSnapshot { weight: share(column.get(KEY_WEIGHT)), rows });
    }
    let code = doc.get(KEY_CODE).map(CodeState::from_value).unwrap_or_default();
    let database_workspace = doc.get(KEY_DATABASE_WORKSPACE).and_then(Value::as_str).filter(|id| is_session_id(id)).map(str::to_owned);
    let (active, maximized) = (index(doc.get(KEY_ACTIVE)).unwrap_or(0), index(doc.get(KEY_MAXIMIZED)));
    Some(GridSnapshot { code, database_workspace, columns, active, maximized })
}

/// What the stored `bytes` say. Never fails: whatever cannot be used is the default.
pub fn decode(bytes: &[u8]) -> Decoded {
    let Ok(Value::Object(doc)) = serde_json::from_slice::<Value>(bytes) else { return Decoded::Default };
    match doc.get(KEY_SCHEMA).and_then(Value::as_u64) {
        Some(SCHEMA_VERSION) => {}
        Some(version) if version > SCHEMA_VERSION => return Decoded::HigherSchema,
        _ => return Decoded::Default,
    }
    let grid = read_snapshot(&doc).and_then(GridModel::restore);
    let settings_pane = doc.get(KEY_PANE).and_then(Value::as_str).filter(|p| pane_key(p)).map(str::to_owned);
    let sidebar_width = doc.get(KEY_SIDEBAR).and_then(Value::as_f64).map(|w| (w as f32).clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX));
    grid.map_or(Decoded::Default, |grid| Decoded::Restored(Box::new(Restored { grid, settings_pane, sidebar_width })))
}

#[cfg(test)]
#[path = "layout_doc_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "layout_runs_tests.rs"]
mod runs_tests;
