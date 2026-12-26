//! What the anchored files are now. Hashing reads files, so it runs on a blocking thread, and one
//! operation reads each file once, however many entries are anchored to it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};

use crate::entry::{Anchor, AnchorStatus, Entry, Freshness};
use crate::error::{coded, Failure};
use crate::ports::WorkspaceFiles;
use crate::sql::EntryRow;
use crate::store::blocking;
use crate::time::Time;

/// The workspace of one operation and what it already hashed there.
pub(crate) struct Files {
    workspace: Result<Box<dyn WorkspaceFiles>, Code>,
    seen: HashMap<(String, String), Result<String, Code>>,
}

impl Files {
    pub(crate) fn new(workspace: Result<Box<dyn WorkspaceFiles>, Error>) -> Self {
        Self { workspace: workspace.map_err(|err| err.code()), seen: HashMap::new() }
    }

    /// Without a workspace: whatever is anchored is stale, and nothing is read.
    pub(crate) fn unopened() -> Self {
        Self { workspace: Err(Code::Internal), seen: HashMap::new() }
    }

    /// Drops what was read, so that the next look at a file reads it again.
    pub(crate) fn forget(&mut self) {
        self.seen.clear();
    }

    /// Reads the files `names`, root and path, on a blocking thread that holds nothing else of the
    /// operation, and waits for all of them no longer than `limit`: a file system that stops
    /// answering keeps that thread, with the names and the workspace, and no more.
    pub(crate) async fn read_within(mut self, names: Vec<(String, String)>, limit: Duration) -> Result<Self, Failure> {
        let given_up = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&given_up);
        let reading = blocking(move || {
            for (root_name, rel_path) in names {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                // Kept, a failure too, so nothing of these names is read again.
                let _ = self.hash(&root_name, &rel_path);
            }
            self
        });
        tokio::time::timeout(limit, reading).await.map_err(|_| {
            given_up.store(true, Ordering::Relaxed);
            coded(Code::DeadlineExceeded, "the files of the workspace did not answer in time")
        })?
    }

    /// The hash of a file now. It blocks.
    pub(crate) fn hash(&mut self, root_name: &str, rel_path: &str) -> Result<String, Code> {
        let workspace = match &self.workspace {
            Ok(workspace) => workspace,
            Err(code) => return Err(*code),
        };
        self.seen
            .entry((root_name.to_owned(), rel_path.to_owned()))
            .or_insert_with(|| workspace.hash(root_name, rel_path).map_err(|err| err.code()))
            .clone()
    }

    /// The status of each anchor and the worst of them. A file that cannot be read is stale.
    pub(crate) fn status(&mut self, anchors: &[Anchor]) -> (Vec<AnchorStatus>, Freshness) {
        let statuses: Vec<AnchorStatus> = anchors
            .iter()
            .map(|anchor| {
                let now = self.hash(&anchor.root_name, &anchor.rel_path);
                let fresh = now.is_ok_and(|hash| hash == anchor.content_hash);
                let freshness = if fresh { Freshness::Fresh } else { Freshness::Stale };
                AnchorStatus { anchor: anchor.clone(), freshness }
            })
            .collect();
        let overall = if statuses.is_empty() {
            Freshness::Unknown
        } else if statuses.iter().all(|status| status.freshness == Freshness::Fresh) {
            Freshness::Fresh
        } else {
            Freshness::Stale
        };
        (statuses, overall)
    }

    pub(crate) fn entry(&mut self, row: EntryRow) -> Entry {
        let (anchor_statuses, freshness) = self.status(&row.anchors);
        entry(row, anchor_statuses, freshness)
    }
}

/// The files the rows are anchored to, by root and path.
pub(crate) fn names<'a>(rows: impl IntoIterator<Item = &'a EntryRow>) -> Vec<(String, String)> {
    let anchors = rows.into_iter().flat_map(|row| &row.anchors);
    anchors.map(|anchor| (anchor.root_name.clone(), anchor.rel_path.clone())).collect()
}

/// The row as an entry, with what was found about its files.
pub(crate) fn entry(row: EntryRow, anchor_statuses: Vec<AnchorStatus>, freshness: Freshness) -> Entry {
    Entry {
        id: row.id,
        workspace_id: row.workspace_id,
        kind: row.kind,
        label: row.label,
        summary: row.summary,
        body: row.body,
        keywords: row.keywords,
        anchors: row.anchors,
        anchor_statuses,
        author: row.author,
        verified: row.verified,
        validity: row.validity,
        invalid_reason: row.invalid_reason,
        superseded_by: row.superseded_by,
        provenance: row.provenance,
        revision: row.revision,
        updated_at: Time::from_millis(row.updated_at),
        freshness,
    }
}
