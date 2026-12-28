//! Everything a rows request reads from the store besides the payloads, in one store call: the
//! session, the window, the parents of its nested items, what of the live and waiting items is
//! stored, and the subagent runs a tool call brought back.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError};

use fugue_platform::errcode::Error;
use fugue_transcript::{Kind, MESSAGE_WAITING};
use fugue_vendorstore::{Reading, Session, StoredItem};

use super::live::SessionLive;
use super::window::{read_window, Cursor, Window};

const RESUMED_CAP: usize = 32;

pub(super) struct Gathered {
    pub(super) row: Session,
    pub(super) window: Window,
    /// The possible parents of the nested items of the window and of the cut turn.
    pub(super) parents: Vec<StoredItem>,
    pub(super) tasks: HashSet<String>,
    /// The streaming items that the store does not hold, of a window that reaches the tail.
    pub(super) unstored: HashSet<String>,
    /// The messages the vendor has not taken, oldest first.
    pub(super) waiting: Vec<StoredItem>,
    /// The stored subagent runs that a tool call of the window brought back and it does not hold.
    pub(super) runs: Vec<StoredItem>,
}

/// The subagent runs that a tool call brought back and that are not among the items read.
fn resumed_ids<'a>(window: &'a [StoredItem], waiting: &'a [StoredItem]) -> Vec<&'a str> {
    let mut seen: HashSet<&str> = window.iter().chain(waiting).map(|item| item.id.as_str()).collect();
    let resumes = |item: &&StoredItem| Kind::parse(&item.kind) == Kind::ToolCall && !item.metadata.resumes.is_empty();
    let named = window.iter().rev().filter(resumes).map(|item| item.metadata.resumes.as_str());
    named.filter(|id| seen.insert(id)).take(RESUMED_CAP).collect()
}

/// What streams and what waits is looked at here, on the store's thread and after the window was
/// read: nothing is committed between the two, however long this call was queued.
pub(super) fn gather(reads: &Reading<'_>, session: &str, cursor: Cursor, live: Option<&Arc<SessionLive>>) -> Result<Gathered, Error> {
    let row = reads.snapshot(session)?;
    let window = read_window(reads, session, cursor)?;
    let tasks: HashSet<String> =
        window.items.iter().chain(&window.older).map(|item| &item.metadata.task_id).filter(|id| !id.is_empty()).cloned().collect();
    let parents = if tasks.is_empty() { Vec::new() } else { reads.parent_candidates(session, &Vec::from_iter(tasks.iter().cloned()))? };
    let mut unstored = HashSet::new();
    let mut waiting = Vec::new();
    if let Some(live) = live {
        if window.at_tail {
            let held: HashSet<&str> = window.items.iter().map(|item| item.id.as_str()).collect();
            for id in live.ids() {
                if !held.contains(id.as_str()) && reads.stored_item(session, &id)?.is_none() {
                    unstored.insert(id);
                }
            }
        }
        let ids = live.waiting.lock().unwrap_or_else(PoisonError::into_inner).clone();
        for id in ids {
            waiting.extend(reads.stored_item(session, &id)?.filter(|item| item.metadata.status == MESSAGE_WAITING));
        }
    }
    let mut runs = Vec::new();
    for id in resumed_ids(&window.items, &waiting) {
        runs.extend(reads.stored_item(session, id)?.filter(|item| Kind::parse(&item.kind) == Kind::Subagent));
    }
    Ok(Gathered { row, window, parents, tasks, unstored, waiting, runs })
}
