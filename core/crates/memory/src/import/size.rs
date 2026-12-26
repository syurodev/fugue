//! What a preview holds in memory: every string and list of it, so that the previews a host keeps
//! can be bounded by their bytes.

use std::mem::size_of;

use super::{Preview, PreviewItem};
use crate::entry::{Anchor, AnchorStatus, Entry, Provenance};

impl Preview {
    /// The bytes this preview holds.
    pub fn bytes(&self) -> usize {
        let items: usize = self.items.iter().map(PreviewItem::bytes).sum();
        let revisions: usize = self.revisions.keys().map(|id| size_of::<(String, u64)>() + id.len()).sum();
        let valid: usize = self.valid.iter().map(String::as_str).map(text).sum();
        self.workspace_name.len() + items + revisions + valid
    }
}

impl PreviewItem {
    pub(crate) fn bytes(&self) -> usize {
        let own = self.item_id.len() + self.entry_id.len() + self.label.len() + self.reject_reason.len();
        let entries: usize = [&self.local, &self.imported].into_iter().flatten().map(entry).sum();
        size_of::<Self>() + own + entries
    }
}

fn text(value: &str) -> usize {
    size_of::<String>() + value.len()
}

fn anchor(value: &Anchor) -> usize {
    size_of::<Anchor>() + value.root_name.len() + value.rel_path.len() + value.content_hash.len()
}

fn entry(value: &Entry) -> usize {
    let Entry { id, workspace_id, label, summary, body, invalid_reason, superseded_by, provenance, .. } = value;
    let texts: usize = [id, workspace_id, label, summary, body, invalid_reason, superseded_by].into_iter().map(String::len).sum();
    let keywords: usize = value.keywords.iter().map(String::as_str).map(text).sum();
    let anchors: usize = value.anchors.iter().map(anchor).sum();
    let statuses: usize =
        value.anchor_statuses.iter().map(|status| size_of::<AnchorStatus>() - size_of::<Anchor>() + anchor(&status.anchor)).sum();
    let Provenance { principal, session_id, role, run_id, import_file } = provenance;
    let origin: usize = [principal, session_id, role, run_id, import_file].into_iter().map(String::len).sum();
    texts + keywords + anchors + statuses + origin
}
