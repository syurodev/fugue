//! The operations, in the shape `encoding/json` gives the Go test's own structs.

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_vendorstore::{Event, Item, ItemMetadata, Session, VendorStore};
use serde::Deserialize;

use crate::decode;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Operation {
    op: String,
    session: Option<SessionInput>,
    #[serde(rename = "ID")]
    id: String,
    expected: i64,
    events: Option<Vec<EventInput>>,
    mode: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct SessionInput {
    #[serde(rename = "ID")]
    id: String,
    vendor: String,
    #[serde(rename = "AccountID")]
    account_id: String,
    role: String,
    state: String,
    #[serde(rename = "TeamID")]
    team_id: String,
    #[serde(rename = "TaskID")]
    task_id: String,
    resume_handle: String,
    #[serde(rename = "ProcessPID")]
    process_pid: i64,
    process_start_token: String,
    process_scope_unit: String,
    #[serde(rename = "WorkspaceID")]
    workspace_id: String,
    workspace_root: String,
    model: String,
    effort: String,
    branch: String,
    worktree_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EventInput {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "ProcessPID")]
    process_pid: i64,
    process_start_token: String,
    process_scope_unit: String,
    resume_handle: String,
    close_reason: String,
    state: String,
    waiting_reason: String,
    permission_mode: String,
    model: Option<String>,
    effort: Option<String>,
    title: String,
    #[serde(rename = "TurnID")]
    turn_id: String,
    turn_origin: String,
    outcome: String,
    failure_code: String,
    stop_proof: String,
    item: Option<ItemInput>,
    payload: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ItemInput {
    metadata: ItemMetadata,
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "TurnID")]
    turn_id: String,
    kind: String,
    revision: i64,
    content: Option<String>,
    raw: Option<String>,
}

fn session(input: SessionInput) -> Session {
    Session {
        id: input.id,
        vendor: input.vendor,
        account_id: input.account_id,
        role: input.role,
        state: input.state,
        team_id: input.team_id,
        task_id: input.task_id,
        resume_handle: input.resume_handle,
        process_pid: input.process_pid,
        process_start_token: input.process_start_token,
        process_scope_unit: input.process_scope_unit,
        workspace_id: input.workspace_id,
        workspace_root: input.workspace_root,
        model: input.model,
        effort: input.effort,
        branch: input.branch,
        worktree_path: input.worktree_path,
        ..Session::default()
    }
}

fn event(input: EventInput) -> Result<Event, Error> {
    let secret = |data: Option<String>| data.as_deref().map(decode).transpose();
    let item = match input.item {
        Some(item) => Some(Item {
            metadata: item.metadata,
            id: item.id,
            turn_id: item.turn_id,
            kind: item.kind,
            revision: item.revision,
            content: secret(item.content)?,
            raw: secret(item.raw)?,
        }),
        None => None,
    };
    Ok(Event {
        kind: input.kind,
        process_pid: input.process_pid,
        process_start_token: input.process_start_token,
        process_scope_unit: input.process_scope_unit,
        resume_handle: input.resume_handle,
        close_reason: input.close_reason,
        state: input.state,
        waiting_reason: input.waiting_reason,
        permission_mode: input.permission_mode,
        model: input.model,
        effort: input.effort,
        title: Secret::new(input.title),
        turn_id: input.turn_id,
        turn_origin: input.turn_origin,
        outcome: input.outcome,
        failure_code: input.failure_code,
        stop_proof: input.stop_proof,
        item,
        moves: false,
        quiet: false,
        payload: secret(input.payload)?,
    })
}

/// Runs one operation and returns the sequence it reached, zero when it has none.
pub(crate) async fn apply(vendor: &VendorStore, operation: Operation) -> Result<i64, Error> {
    let id = operation.id.as_str();
    match operation.op.as_str() {
        "create" => vendor.create_session(operation.session.map(session).unwrap_or_default()).await?,
        "append" => {
            let events = operation.events.unwrap_or_default().into_iter().map(event).collect::<Result<_, _>>()?;
            return vendor.append_batch(id, operation.expected, events).await;
        }
        "policy" => vendor.update_policy(id, operation.expected, &operation.mode).await?,
        "purge" => vendor.purge_session(id).await?,
        "recover" => drop(vendor.recover().await?),
        "prove" => vendor.prove_closed_stop(id).await?,
        _ => return Err(Error::new(Code::InvalidArgument, "unknown operation")),
    }
    Ok(0)
}
