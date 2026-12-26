//! The answers in the shape the Go vectors write them.

use serde_json::{json, Value};

use crate::{Board, Change, ItemRef, Link, ListPage, Note, Snapshot, TopicSnapshot, WorkItem, WorkItemSummary};

fn millis(time: std::time::SystemTime) -> i64 {
    crate::time::millis(time)
}

fn snapshot(value: Option<&Snapshot>) -> Value {
    value.map_or(Value::Null, |s| {
        json!({
            "source": s.source.as_str(), "status_name": s.status_name, "status_category": s.status_category.as_str(),
            "fetched_at_ms": millis(s.fetched_at), "title": s.title, "assignee": s.assignee, "fields": s.fields,
        })
    })
}

pub(crate) fn link(l: &Link) -> Value {
    json!({
        "link_id": l.link_id, "item_id": l.item_id, "target_kind": l.target_kind.as_str(), "target_ref": l.target_ref,
        "source": l.source.as_str(), "state": l.state.as_str(), "first_at_ms": millis(l.first_at), "last_at_ms": millis(l.last_at),
    })
}

pub(crate) fn summary(s: &WorkItemSummary) -> Value {
    json!({
        "item_id": s.item_id, "kind": s.kind.as_str(), "external_key": s.external_key, "external_site": s.external_site,
        "board_key": s.board_key, "workspace_id": s.workspace_id, "status": s.status_category.as_str(),
        "archived_at_ms": s.archived_at.map(millis), "revision": s.revision, "created_at_ms": millis(s.created_at),
        "updated_at_ms": millis(s.updated_at), "vault_locked": s.vault_locked, "title": s.title,
        "snapshot": snapshot(s.snapshot.as_ref()),
    })
}

pub(crate) fn item(w: &WorkItem) -> Value {
    let mut view = summary(&WorkItemSummary {
        item_id: w.item_id.clone(),
        kind: w.kind,
        external_key: w.external_key.clone(),
        external_site: w.external_site.clone(),
        board_key: w.board_key.clone(),
        workspace_id: w.workspace_id.clone(),
        status_category: w.status_category,
        archived_at: w.archived_at,
        revision: w.revision,
        created_at: w.created_at,
        updated_at: w.updated_at,
        vault_locked: w.vault_locked,
        title: w.title.clone(),
        snapshot: w.snapshot.clone(),
    });
    let steps: Vec<Value> =
        w.steps.iter().map(|s| json!({"step_id": s.step_id, "position": s.position, "done": s.done, "content": s.content})).collect();
    view["roots"] = json!(w.roots);
    view["links"] = w.links.iter().map(link).collect();
    view["steps"] = Value::Array(steps);
    view["note"] = w.note.as_ref().map_or(Value::Null, note);
    view
}

pub(crate) fn note(n: &Note) -> Value {
    json!({"revision": n.revision, "markdown": n.markdown})
}

pub(crate) fn page(p: &ListPage) -> Value {
    json!({"items": p.items.iter().map(summary).collect::<Vec<_>>(), "next_cursor": p.next_cursor})
}

pub(crate) fn topic(t: &TopicSnapshot) -> Value {
    json!({"items": t.items.iter().map(summary).collect::<Vec<_>>(), "sequence": t.sequence, "vault_locked": t.vault_locked})
}

pub(crate) fn changes(list: &[Change]) -> Value {
    list.iter()
        .map(|c| {
            json!({"sequence": c.sequence, "item_id": c.item_id, "workspace_id": c.workspace_id, "kind": c.kind, "at_ms": millis(c.at)})
        })
        .collect()
}

pub(crate) fn board(b: &Board) -> Value {
    json!({"workspace_id": b.workspace_id, "key_prefix": b.key_prefix, "next_number": b.next_number, "revision": b.revision})
}

pub(crate) fn refs(list: &[ItemRef]) -> Value {
    list.iter().map(|r| json!({"item_id": r.item_id, "workspace_id": r.workspace_id, "external_site": r.external_site})).collect()
}
