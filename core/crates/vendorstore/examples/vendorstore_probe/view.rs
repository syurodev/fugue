//! Everything the reads return, with each payload ID replaced by what it opens to.

use fugue_platform::errcode::Error;
use fugue_vendorstore::{ItemMetadata, RecordedEvent, Session, StoredItem, TurnState, VendorStore};
use serde_json::{json, Value};

use crate::internal;

const PAGE: usize = 1000;

async fn opened(vendor: &VendorStore, session: &str, id: &str) -> Result<String, Error> {
    if id.is_empty() {
        return Ok(String::new());
    }
    let plain = vendor.open_payload(session, id).await?;
    Ok(String::from_utf8_lossy(plain.reveal()).into_owned())
}

fn metadata(metadata: &ItemMetadata) -> Result<Value, Error> {
    serde_json::from_str(&metadata.to_json()?).map_err(internal("metadata"))
}

async fn items(vendor: &VendorStore, session: &str, found: &[StoredItem]) -> Result<Vec<Value>, Error> {
    let mut out = Vec::new();
    for item in found {
        out.push(json!({
            "id": item.id, "turn_id": item.turn_id, "kind": item.kind, "sequence": item.sequence,
            "revision": item.revision, "created_at": item.created_at, "updated_at": item.updated_at,
            "turn_origin": item.turn_origin, "metadata": metadata(&item.metadata)?,
            "content": opened(vendor, session, &item.payload_id).await?,
            "raw": opened(vendor, session, &item.raw_payload_id).await?,
        }));
    }
    Ok(out)
}

async fn event(vendor: &VendorStore, session: &str, event: RecordedEvent) -> Result<Value, Error> {
    let data = event.metadata;
    let item = match &data.item_metadata {
        Some(item) => metadata(item)?,
        None => Value::Null,
    };
    Ok(json!({
        "sequence": event.sequence, "type": event.kind, "recorded_at": event.recorded_at,
        "turn_origin": event.turn_origin, "payload": opened(vendor, session, &event.payload_id).await?,
        "content": opened(vendor, session, &data.content_id).await?,
        "raw": opened(vendor, session, &data.raw_id).await?,
        "item_id": data.item_id, "state": data.state, "waiting_reason": data.waiting_reason,
        "turn_id": data.turn_id, "metadata_origin": data.turn_origin, "outcome": data.outcome,
        "failure_code": data.failure_code, "stop_proof": data.stop_proof, "item_kind": data.item_kind,
        "item_turn_id": data.item_turn_id, "item_revision": data.item_revision, "item_metadata": item,
    }))
}

fn turns(found: &[TurnState]) -> Vec<Value> {
    found.iter().map(|t| json!({"id": t.id, "origin": t.origin, "state": t.state, "outcome": t.outcome})).collect()
}

async fn session(vendor: &VendorStore, info: Session) -> Result<Value, Error> {
    let id = info.id.as_str();
    let title = vendor.session_title(&info).await.map(|title| title.reveal().clone()).unwrap_or_default();
    let mut events = Vec::new();
    for recorded in vendor.events_since(id, 0, PAGE).await? {
        events.push(event(vendor, id, recorded).await?);
    }
    let (_, open_turns, open) = vendor.overview(id).await?;
    Ok(json!({
        "id": info.id, "vendor": info.vendor, "account_id": info.account_id, "role": info.role, "state": info.state,
        "last_sequence": info.last_sequence, "team_id": info.team_id, "task_id": info.task_id,
        "resume_handle": info.resume_handle, "waiting_reason": info.waiting_reason,
        "approval_mode": info.approval_mode, "close_reason": info.close_reason, "stop_proof": info.stop_proof,
        "process_pid": info.process_pid, "process_start_token": info.process_start_token,
        "process_scope_unit": info.process_scope_unit, "policy_revision": info.policy_revision,
        "created_at": info.created_at, "updated_at": info.updated_at, "workspace_id": info.workspace_id,
        "workspace_root": info.workspace_root, "model": info.model, "effort": info.effort,
        "permission_mode": info.permission_mode, "branch": info.branch, "worktree_path": info.worktree_path,
        "title": title, "events": events,
        "items": items(vendor, id, &vendor.transcript(id, 0, PAGE).await?).await?,
        "open_turns": turns(&open_turns),
        "open_items": items(vendor, id, &open).await?,
        "turns": turns(&vendor.session_turns(id).await?),
        "last_outcome": vendor.last_turn_outcome(id).await?,
        "unsettled": items(vendor, id, &vendor.unsettled_items(id).await?).await?,
        "subagent_related": items(vendor, id, &vendor.subagent_related(id, PAGE).await?).await?,
        "revision": vendor.command_revision(id).await?,
    }))
}

pub(crate) async fn view(vendor: &VendorStore) -> Result<Value, Error> {
    let (found, last) = vendor.session_list().await?;
    let mut sessions = Vec::new();
    for info in found {
        sessions.push(session(vendor, info).await?);
    }
    let changes: Vec<Value> = vendor
        .session_changes_since(0, PAGE)
        .await?
        .into_iter()
        .map(|c| {
            json!({
                "sequence": c.sequence, "session_id": c.session_id, "kind": c.kind.as_str(), "state": c.state,
                "waiting_reason": c.waiting_reason, "permission_mode": c.permission_mode, "effort": c.effort,
            })
        })
        .collect();
    Ok(json!({"sessions": sessions, "changes": changes, "last_change": last}))
}
