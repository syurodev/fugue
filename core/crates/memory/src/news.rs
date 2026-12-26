//! What the `memory` topic carries, byte for byte as the Go host marshals it. It names entries and
//! counts them, never their text.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::entry::WrittenEvent;
use crate::gojson::string;

/// The Host API topic of memory writes.
pub const MEMORY_TOPIC: &str = "memory";
/// The type of the event of one write.
pub const MEMORY_EVENT: &str = "MemoryEntryWritten";

/// The payload of the event of one write.
pub fn event_payload(event: &WrittenEvent) -> Vec<u8> {
    let mut out = String::from("{\"entry_id\":");
    string(&mut out, &event.entry_id);
    out.push_str(",\"workspace_id\":");
    string(&mut out, &event.workspace_id);
    // Writing to a string cannot fail.
    let _ = write!(out, ",\"revision\":{},\"author\":\"{}\",\"op\":\"{}\"", event.revision, event.author, event.op);
    if let Some(count) = event.unverified_count {
        let _ = write!(out, ",\"unverified_count\":{count}");
    }
    out.push('}');
    out.into_bytes()
}

/// The snapshot of the topic: the unverified entries of each workspace that has any.
pub fn snapshot_payload(counts: &BTreeMap<String, u64>) -> Vec<u8> {
    let mut out = String::from("{\"unverified\":{");
    for (at, (workspace_id, count)) in counts.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        string(&mut out, workspace_id);
        let _ = write!(out, ":{count}");
    }
    out.push_str("}}");
    out.into_bytes()
}
