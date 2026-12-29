//! The changes of the transcript as they are made ready for the journal, one by one or several in
//! one commit. Several are stored whole or not at all, and each is published only after the
//! commit, in the order given, with the row that change left (FUG-668).

use std::sync::Weak;
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_transcript::{fit_storage, Content, Item, Metadata, MESSAGE_CUT_OFF};
use fugue_vault::sealing::MAX_PAYLOAD_PLAINTEXT_BYTES;
use fugue_vendorstore::{Event as StoreEvent, Item as StoreItem, ItemMetadata};

use super::live::fit;
use super::Transcripts;

const RECORDED: &str = "TranscriptItemRecorded";
const UPDATED: &str = "TranscriptItemUpdated";

/// One change made ready: what goes to the store and what is published from it.
pub(crate) struct Prepared {
    /// The item as the caller gave it, and for an update the one it replaces.
    pub(crate) item: Item,
    pub(crate) before: Option<Item>,
    /// The revision the item has once stored.
    revision: u64,
    stored: StoreItem,
    content: Option<Content>,
}

impl Prepared {
    /// The bytes of content and raw vendor event it has to store.
    pub(crate) fn bytes(&self) -> usize {
        [&self.stored.content, &self.stored.raw].into_iter().flatten().map(|data| data.reveal().len()).sum()
    }

    /// The event that stores the change; the prepared row moves into it.
    fn event(&mut self) -> StoreEvent {
        let mut event = StoreEvent::new(if self.before.is_some() { UPDATED } else { RECORDED });
        event.item = Some(std::mem::take(&mut self.stored));
        event
    }
}

/// Why several changes did not all reach their readers.
pub(crate) enum Unstored {
    /// Nothing was stored; the changes are given back.
    Refused(Vec<Prepared>, Error),
    /// All of them are stored, and telling of one failed.
    Unpublished(Error),
}

impl Transcripts {
    /// Makes a new item ready. One that cannot be stored is given back: a write of it alone says why.
    pub(crate) fn prepare_record(&self, item: Item, raw: &[u8]) -> Result<Prepared, Box<Item>> {
        match item.validate().and_then(|()| stored_item(&item, raw, 0)) {
            Ok((stored, content)) => Ok(Prepared { item, before: None, revision: 1, stored, content }),
            Err(_) => Err(Box::new(item)),
        }
    }

    /// As [`Transcripts::prepare_record`], for a later revision of an item.
    pub(crate) fn prepare_update(&self, before: Item, next: Item, raw: &[u8]) -> Result<Prepared, Box<(Item, Item)>> {
        let prepared = fugue_transcript::validate_update(&before, &next).and_then(|()| {
            let replaced = i64::try_from(next.revision).map_err(|_| Error::new(Code::Internal, "transcript revision out of range"))?;
            stored_item(&next, raw, replaced)
        });
        match prepared {
            Ok((stored, content)) => {
                let revision = next.revision + 1;
                Ok(Prepared { item: next, before: Some(before), revision, stored, content })
            }
            Err(_) => Err(Box::new((before, next))),
        }
    }

    /// Stores the changes with the sequences after `expected`, in one commit, and then publishes
    /// each. It returns how many sequences were taken.
    pub(crate) async fn store_prepared(&self, session: &str, expected: i64, mut changes: Vec<Prepared>) -> Result<i64, Unstored> {
        if changes.is_empty() {
            return Ok(0);
        }
        // The pin and the completion come before the append: the durable events that follow carry
        // the final states, so no older view may follow them.
        let live = self.live_of(session);
        if let Some(live) = &live {
            for change in &changes {
                live.complete(&change.item.id, change.revision);
            }
        }
        let events = changes.iter_mut().map(Prepared::event).collect();
        let appended = self.store.append_items(session, expected, events).await;
        let forget = |id: &str| live.iter().for_each(|live| live.forget(id));
        let appended = match appended {
            Ok(appended) => appended,
            Err(err) => {
                changes.iter().for_each(|change| forget(&change.item.id));
                return Err(Unstored::Refused(changes, err));
            }
        };
        let taken = appended.sequence - expected;
        let observer = self.observer.get().and_then(Weak::upgrade);
        let mut failed = None;
        for ((at, row), change) in (expected + 1..).zip(appended.items).zip(changes.drain(..)) {
            if let Some(observer) = &observer {
                observer.committed(session, &change.item);
            }
            if let Err(err) = self.publish_row(session, at, row, change.content).await {
                failed.get_or_insert(err);
            }
            forget(&change.item.id);
        }
        failed.map_or(Ok(taken), |err| Err(Unstored::Unpublished(err)))
    }
}

/// The row the store gets for `item`, which replaces revision `replaced` (zero: a new one), and
/// its content as it fits the payload limit.
pub(super) fn stored_item(item: &Item, raw: &[u8], replaced: i64) -> Result<(StoreItem, Option<Content>), Error> {
    let fitted = fit(item.content.clone(), MAX_PAYLOAD_PLAINTEXT_BYTES)?;
    let raw = fit_storage(raw, MAX_PAYLOAD_PLAINTEXT_BYTES as i64);
    let mut metadata = item.metadata.as_ref().map(stored_metadata).unwrap_or_default();
    if item.turn_id.starts_with("vendor-") {
        metadata.origin = "vendor".to_owned();
    }
    metadata.content_truncated = fitted.original > 0;
    metadata.original_content_bytes = i64::try_from(fitted.original).unwrap_or(i64::MAX);
    metadata.raw_truncated = raw.1;
    metadata.original_raw_bytes = if raw.1 { i64::try_from(raw.2).unwrap_or(i64::MAX) } else { 0 };
    let stored = StoreItem {
        metadata,
        id: item.id.clone(),
        turn_id: item.turn_id.clone(),
        kind: item.kind.as_str().to_owned(),
        revision: replaced,
        content: fitted.data.map(Secret::new),
        raw: (!raw.0.is_empty()).then(|| Secret::new(raw.0)),
    };
    Ok((stored, fitted.content))
}

fn cut_off(cut: bool) -> String {
    if cut {
        MESSAGE_CUT_OFF.to_owned()
    } else {
        String::new()
    }
}

/// The allowlisted part of an item's metadata (INV-09).
fn stored_metadata(metadata: &Metadata) -> ItemMetadata {
    let mut m = ItemMetadata::default();
    match metadata {
        Metadata::UserMessage(v) => (m.origin, m.status) = (v.origin.clone(), v.status.clone()),
        Metadata::AssistantMessage(v) => (m.model, m.task_id, m.status) = (v.model_id.clone(), v.task_id.clone(), cut_off(v.cut_off)),
        Metadata::Reasoning(v) => {
            (m.reasoning_state, m.task_id, m.status) = (v.status.clone(), v.task_id.clone(), cut_off(v.cut_off));
        }
        Metadata::ToolCall(v) => {
            (m.tool, m.status, m.exit_code, m.duration_millis) = (v.tool_name.clone(), v.status.clone(), v.exit_code, millis(v.duration));
            (m.worker_id, m.task_id, m.resumes) = (v.worker_id.clone(), v.task_id.clone(), v.resumes.clone());
        }
        Metadata::FileChange(v) => {
            (m.change_kind, m.lines_added, m.lines_removed, m.task_id) = (v.change.clone(), v.added, v.removed, v.task_id.clone());
        }
        Metadata::Approval(v) => {
            (m.request_kind, m.decision) = (v.request_type.clone(), v.decision.clone());
            (m.decider, m.receipt) = (v.decider.clone(), v.receipt.clone());
        }
        Metadata::Plan(v) => (m.step_count, m.current_step) = (v.steps, v.current),
        Metadata::Subagent(v) => {
            (m.status, m.task_id, m.tool, m.step_count) = (v.status.clone(), v.task_id.clone(), v.tool_name.clone(), v.steps);
            (m.duration_millis, m.background, m.model) = (millis(v.duration), v.background, v.model_id.clone());
            m.report_sent = v.report_sent.clone();
        }
        Metadata::Command(v) => m.source = v.source.clone(),
        Metadata::TeamProposal(v) => (m.proposal_id, m.agent_count, m.decision) = (v.proposal_id.clone(), v.agents, v.decision.clone()),
        Metadata::TaskLink(v) => (m.task_id, m.agent, m.status) = (v.task_id.clone(), v.agent_id.clone(), v.status.clone()),
        Metadata::Usage(v) => {
            (m.input_tokens, m.output_tokens, m.cache_tokens, m.cost) = (v.input_tokens, v.output_tokens, v.cache_tokens, v.cost);
        }
        Metadata::Quota(v) => {
            (m.account, m.window, m.used) = (v.account_id.clone(), v.window.clone(), v.used);
            m.reset_at = fugue_platform::clock::rfc3339_utc(v.resets_at.unwrap_or(SystemTime::UNIX_EPOCH));
        }
        Metadata::Notice(v) => {
            (m.level, m.code, m.finding_count) = (v.level.clone(), v.code.clone(), v.findings);
            (m.finding_files, m.scan_incomplete, m.resumes) = (v.files, v.scan_incomplete, v.run.clone());
        }
        Metadata::TurnDiff(v) => {
            (m.status, m.files_added, m.files_modified) = (v.status.clone(), v.files_added, v.files_modified);
            (m.files_deleted, m.files_renamed, m.overlapped) = (v.files_deleted, v.files_renamed, v.overlapped);
            (m.lines_added, m.lines_removed) = (v.lines_added, v.lines_removed);
        }
    }
    m
}

fn millis(nanos: i64) -> i64 {
    nanos / 1_000_000
}
