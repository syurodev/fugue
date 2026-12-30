//! The Memory part of the layout document (FUG-448), with the key names the Electron client wrote
//! (`layoutDocument.ts`).
//!
//! Purpose: read a slot's payload defensively (the text may be hand-edited) and write it back.
//! Owner: the store layer. Callers: `layout_doc.rs`.

use serde_json::{json, Map, Value};

use crate::grid_types::SlotKind;
use crate::slot_payload::SlotPayload;

const KEY_WORKSPACE: &str = "workspace_id";

/// The payload of a slot of `kind`; None when the kind has none or what is written cannot be used.
pub(crate) fn read(slot: &Map<String, Value>, kind: SlotKind) -> Option<SlotPayload> {
    let payload = match kind {
        SlotKind::Memory => SlotPayload::Memory { workspace_id: slot.get(KEY_WORKSPACE)?.as_str()?.to_owned() },
        _ => return None,
    };
    payload.is_usable().then_some(payload)
}

/// Writes `payload` into `slot`. False, with nothing written, when it is unusable.
pub(crate) fn write(slot: &mut Map<String, Value>, payload: &SlotPayload) -> bool {
    if !payload.is_usable() {
        return false;
    }
    match payload {
        SlotPayload::Memory { workspace_id } => slot.insert(KEY_WORKSPACE.into(), json!(workspace_id)),
    };
    true
}

#[cfg(test)]
#[path = "layout_payload_tests.rs"]
mod tests;
