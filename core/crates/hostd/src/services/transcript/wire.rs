//! The proto form of entries, items, events and deltas. The port of the entry half of
//! `internal/hostapi/transcript_handler.go` and `transcript_topics.go`.

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_rpc::encode_message;
use fugue_transcript::Kind;
use fugue_vendorstore::{ItemMetadata, RecordedEvent, StoredItem, TurnState};

use super::content::View;

pub(super) fn u32_of(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

pub(super) fn u64_of(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(super) fn i32_of(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

fn sequence(value: i64) -> Result<u64, Error> {
    u64::try_from(value).map_err(|_| Error::new(Code::Internal, "negative vendor sequence"))
}

pub(super) fn kind(kind: &str) -> pb::TranscriptKind {
    use pb::TranscriptKind as K;
    match Kind::parse(kind) {
        Kind::UserMessage => K::TRANSCRIPT_KIND_USER_MESSAGE,
        Kind::AssistantMessage => K::TRANSCRIPT_KIND_ASSISTANT_MESSAGE,
        Kind::Reasoning => K::TRANSCRIPT_KIND_REASONING,
        Kind::ToolCall => K::TRANSCRIPT_KIND_TOOL_CALL,
        Kind::FileChange => K::TRANSCRIPT_KIND_FILE_CHANGE,
        Kind::Approval => K::TRANSCRIPT_KIND_APPROVAL,
        Kind::Plan => K::TRANSCRIPT_KIND_PLAN,
        Kind::Subagent => K::TRANSCRIPT_KIND_SUBAGENT,
        Kind::Command => K::TRANSCRIPT_KIND_COMMAND,
        Kind::TeamProposal => K::TRANSCRIPT_KIND_TEAM_PROPOSAL,
        Kind::TaskLink => K::TRANSCRIPT_KIND_TASK_LINK,
        Kind::Usage => K::TRANSCRIPT_KIND_USAGE,
        Kind::Quota => K::TRANSCRIPT_KIND_QUOTA,
        Kind::Notice => K::TRANSCRIPT_KIND_NOTICE,
        Kind::TurnDiff => K::TRANSCRIPT_KIND_TURN_DIFF,
        Kind::Unknown => K::TRANSCRIPT_KIND_UNSPECIFIED,
    }
}

fn metadata(m: &ItemMetadata) -> pb::TranscriptMetadata {
    macro_rules! copied {
        ($($field:ident),*) => {
            pb::TranscriptMetadata { $($field: m.$field.clone(),)* exit_code: m.exit_code.map(i32_of), ..Default::default() }
        };
    }
    copied!(
        origin,
        model,
        reasoning_state,
        tool,
        status,
        duration_millis,
        worker_id,
        background,
        change_kind,
        lines_added,
        lines_removed,
        request_kind,
        decision,
        decider,
        receipt,
        step_count,
        current_step,
        source,
        proposal_id,
        agent_count,
        task_id,
        agent,
        input_tokens,
        output_tokens,
        cache_tokens,
        cost,
        account,
        window,
        used,
        reset_at,
        level,
        code,
        files_added,
        files_modified,
        files_deleted,
        files_renamed,
        overlapped,
        content_truncated,
        raw_truncated,
        original_content_bytes,
        original_raw_bytes
    )
}

pub(super) fn files(files: &[fugue_transcript::FileSummary]) -> Vec<pb::TranscriptFileSummary> {
    let file = |f: &fugue_transcript::FileSummary| pb::TranscriptFileSummary {
        header: f.header.clone(),
        added: u32_of(f.added),
        removed: u32_of(f.removed),
        ..Default::default()
    };
    files.iter().map(file).collect()
}

fn view(view: View) -> pb::TranscriptView {
    let hook = view.hook.map(|hook| pb::TranscriptHookView {
        name: hook.name,
        event: hook.event,
        outcome: hook.outcome,
        exit_code: i32_of(hook.exit_code),
        answered: hook.answered,
        ..Default::default()
    });
    let mut out = pb::TranscriptView {
        text: view.text,
        truncated: view.truncated,
        cut_at: u32_of(view.cut_at),
        omitted_bytes: u32_of(view.omitted_bytes),
        files: files(&view.files),
        title: view.title,
        input: view.input,
        steps: view.steps,
        exit_code: view.exit_code.map(i32_of),
        link: view.link,
        ..Default::default()
    };
    if let Some(hook) = hook {
        out.hook = hook.into();
    }
    out
}

/// One entry of a page. A locked entry carries no view content.
pub(super) fn entry(item: &StoredItem, shown: Option<View>, locked: bool) -> Result<pb::TranscriptEntry, Error> {
    Ok(pb::TranscriptEntry {
        item_id: item.id.clone(),
        turn_id: item.turn_id.clone(),
        kind: kind(&item.kind).into(),
        sequence: sequence(item.sequence)?,
        revision: sequence(item.revision)?,
        created_at: item.created_at.clone(),
        updated_at: item.updated_at.clone(),
        metadata: metadata(&item.metadata).into(),
        view: view(shown.unwrap_or_default()).into(),
        content_locked: locked,
        turn_origin: item.turn_origin.clone(),
        ..Default::default()
    })
}

pub(super) fn detail_item(entry: pb::TranscriptEntry, content_json: Vec<u8>) -> pb::TranscriptItemResponse {
    let detail = pb::TranscriptDetail { entry: entry.into(), content_json, ..Default::default() };
    pb::TranscriptItemResponse { item: detail.into(), ..Default::default() }
}

/// An open item in the durable snapshot; `shown` is `None` while the vault is locked.
pub(super) fn durable_item(item: &StoredItem, shown: Option<View>) -> Result<pb::TranscriptDurableItem, Error> {
    let mut out = pb::TranscriptDurableItem {
        item_id: item.id.clone(),
        turn_id: item.turn_id.clone(),
        kind: kind(&item.kind).into(),
        sequence: sequence(item.sequence)?,
        revision: sequence(item.revision)?,
        metadata: metadata(&item.metadata).into(),
        turn_origin: item.turn_origin.clone(),
        ..Default::default()
    };
    if let Some(shown) = shown.filter(|shown| !shown.is_empty()) {
        out.view = view(shown).into();
    }
    Ok(out)
}

pub(super) fn snapshot(
    sequence: u64,
    session_state: &str,
    turns: &[TurnState],
    content_locked: bool,
    items: Vec<pb::TranscriptDurableItem>,
) -> Vec<u8> {
    let turn = |t: &TurnState| pb::TranscriptTurnState {
        turn_id: t.id.clone(),
        turn_origin: t.origin.clone(),
        state: t.state.clone(),
        outcome: t.outcome.clone(),
        ..Default::default()
    };
    encode_message(&pb::TranscriptSnapshot {
        sequence,
        session_state: session_state.to_owned(),
        turns: turns.iter().map(turn).collect(),
        content_locked,
        items,
        ..Default::default()
    })
}

/// The event of a committed item. `at` is the sequence of the commit, which for an update is not the
/// sequence the item was first written at.
pub(super) fn item_event(item: &StoredItem, at: u64, shown: Option<View>) -> Result<Vec<u8>, Error> {
    let mut out = pb::TranscriptItemEvent {
        item_id: item.id.clone(),
        turn_id: item.turn_id.clone(),
        kind: kind(&item.kind).into(),
        sequence: at,
        revision: sequence(item.revision)?,
        metadata: metadata(&item.metadata).into(),
        turn_origin: item.turn_origin.clone(),
        ..Default::default()
    };
    if let Some(shown) = shown {
        out.view = view(shown).into();
    }
    Ok(encode_message(&out))
}

/// The item event of a journal record, which has metadata only.
pub(super) fn journal_item(record: &RecordedEvent, sequence: u64, revision: u64) -> Vec<u8> {
    let meta = &record.metadata;
    encode_message(&pb::TranscriptItemEvent {
        item_id: meta.item_id.clone(),
        turn_id: meta.item_turn_id.clone(),
        kind: kind(&meta.item_kind).into(),
        sequence,
        revision,
        metadata: metadata(&meta.item_metadata.clone().unwrap_or_default()).into(),
        turn_origin: record.turn_origin.clone(),
        ..Default::default()
    })
}

pub(super) fn state_event(record: &RecordedEvent) -> Vec<u8> {
    let meta = &record.metadata;
    encode_message(&pb::TranscriptStateEvent {
        turn_id: meta.turn_id.clone(),
        state: meta.state.clone(),
        waiting_reason: meta.waiting_reason.clone(),
        outcome: meta.outcome.clone(),
        failure_code: meta.failure_code.clone(),
        stop_proof: meta.stop_proof.clone(),
        turn_origin: record.turn_origin.clone(),
        ..Default::default()
    })
}

pub(super) fn delta_of(item: &str, base_revision: u64, item_kind: Kind, shown: View) -> pb::TranscriptDelta {
    pb::TranscriptDelta {
        item_id: item.to_owned(),
        base_revision,
        view: view(shown).into(),
        kind: kind(item_kind.as_str()).into(),
        ..Default::default()
    }
}

pub(super) fn delta(item: &str, base_revision: u64, item_kind: Kind, shown: View) -> Vec<u8> {
    encode_message(&delta_of(item, base_revision, item_kind, shown))
}

pub(super) fn delta_snapshot(content_locked: bool, items: Vec<pb::TranscriptDelta>) -> Vec<u8> {
    encode_message(&pb::TranscriptDeltaSnapshot { content_locked, items, ..Default::default() })
}
