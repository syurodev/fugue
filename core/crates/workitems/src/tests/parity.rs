//! The vectors of `internal/workitems/rust_store_parity_test.go`: the calls Go made and what it
//! answered, and the rows it left. The rows this store writes go to `testdata/rust_store.json`,
//! which the Go test reads; `UPDATE_RUST_VECTORS=1` rewrites it.

use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{json, Value};

use super::rows::without_sealed_bytes;
use super::{views, Fixture};
use crate::{
    ChangesError, CreateLocalInput, DismissInput, Failure, LinkInput, LinkSource, LinkState, LinkTargetKind, ListFilter, ListView,
    Snapshot, SnapshotSource, StatusCategory, StepInput,
};

const GO_STORE: &str = include_str!("../../testdata/go_store.json");

fn text<'a>(op: &'a Value, field: &str) -> &'a str {
    op[field].as_str().unwrap_or("")
}

fn number(op: &Value, field: &str) -> i64 {
    op[field].as_i64().unwrap_or(0)
}

fn revision(op: &Value) -> u64 {
    op["rev"].as_u64().unwrap_or(0)
}

fn filter(op: &Value) -> ListFilter {
    ListFilter {
        workspace_id: text(op, "workspace").into(),
        include_archived: op["include_archived"].as_bool().unwrap_or(false),
        status_category: StatusCategory::parse(text(op, "status")),
        view: if text(op, "view") == "mine" { ListView::Mine } else { ListView::All },
        cursor: text(op, "cursor").into(),
        limit: usize::try_from(number(op, "limit")).unwrap(),
    }
}

/// The operation with its long input written out.
fn expand(op: &Value) -> Value {
    let mut out = op.clone();
    let Some(times) = op["repeat"].as_u64().and_then(|times| usize::try_from(times).ok()) else { return out };
    for field in ["title", "markdown"] {
        if let Some(short) = op[field].as_str() {
            out[field] = Value::String(short.repeat(times));
        }
    }
    if let Some(step) = op["steps"].as_array().and_then(|steps| steps.first()) {
        let content = text(step, "content");
        out["steps"] = match content {
            "many" => Value::Array(vec![step.clone(); times]),
            content => json!([{ "content": content.repeat(times) }]),
        };
    }
    out
}

/// `None` for a word no value of this crate stands for: a caller of this crate cannot say it.
async fn call(fixture: &Fixture, op: &Value) -> Option<Result<Value, Failure>> {
    let items = &fixture.items;
    let item = text(op, "item");
    let status = || match text(op, "status") {
        "" => Some(None),
        word => StatusCategory::parse(word).map(Some),
    };
    let target = || LinkTargetKind::parse(text(op, "target_kind"));
    let answer = match text(op, "op") {
        "advance" => {
            fixture.clock.fake.advance(Duration::from_millis(u64::try_from(number(op, "advance_ms")).unwrap()));
            Ok(Value::Null)
        }
        "lock" => {
            fixture.vault.lock();
            Ok(Value::Null)
        }
        "unlock" => {
            fixture.unlock().await;
            Ok(Value::Null)
        }
        "create_local" => {
            let input = CreateLocalInput {
                workspace_id: text(op, "workspace").into(),
                workspace_name: text(op, "workspace_name").into(),
                key_prefix_override: text(op, "prefix").into(),
                title: text(op, "title").into(),
                status_category: status()?,
            };
            items.create_local_item(input).await.map(|w| views::item(&w))
        }
        "jira" => items
            .get_or_create_jira_item(text(op, "workspace"), text(op, "site"), text(op, "key"))
            .await
            .map(|(w, created)| json!({"created": created, "item": views::item(&w)})),
        "snapshot" => {
            let snapshot = Snapshot {
                source: SnapshotSource::parse(text(op, "source"))?,
                status_name: text(op, "status_name").into(),
                status_category: status()??,
                fetched_at: UNIX_EPOCH + Duration::from_millis(u64::try_from(number(op, "fetched_at_ms")).unwrap()),
                title: text(op, "title").into(),
                assignee: text(op, "assignee").into(),
                fields: serde_json::from_value::<Option<BTreeMap<String, String>>>(op["fields"].clone()).unwrap().unwrap_or_default(),
            };
            items.upsert_snapshot(item, snapshot).await.map(|()| Value::Null)
        }
        "link" => {
            let input = LinkInput {
                item_id: item.into(),
                target_kind: target()?,
                target_ref: text(op, "target_ref").into(),
                source: LinkSource::parse(text(op, "source"))?,
                state: LinkState::parse(text(op, "state"))?,
            };
            items.link_item(input).await.map(|l| views::link(&l))
        }
        "dismiss" => {
            let input = DismissInput { item_id: item.into(), target_kind: target()?, target_ref: text(op, "target_ref").into() };
            items.dismiss_link(input).await.map(|l| views::link(&l))
        }
        "roots" => {
            let roots = serde_json::from_value::<Option<Vec<String>>>(op["roots"].clone()).unwrap().unwrap_or_default();
            items.set_roots(item, revision(op), roots).await.map(|w| views::item(&w))
        }
        "steps" => {
            let steps = op["steps"].as_array().map_or(&[][..], Vec::as_slice);
            let steps = steps
                .iter()
                .map(|step| StepInput {
                    step_id: text(step, "step_id").into(),
                    done: step["done"].as_bool().unwrap_or(false),
                    content: text(step, "content").into(),
                })
                .collect();
            items.update_steps(item, revision(op), steps).await.map(|w| views::item(&w))
        }
        "note" => items.update_note(item, revision(op), text(op, "markdown").into()).await.map(|n| views::note(&n)),
        "status" => items.set_local_status(item, revision(op), status()??).await.map(|w| views::item(&w)),
        "archive" => items.archive_work_item(item, revision(op)).await.map(|w| views::item(&w)),
        "restore" => items.restore_work_item(item, revision(op)).await.map(|w| views::item(&w)),
        "pr_updated" => items.record_pr_updated(item).await.map(|()| Value::Null),
        _ => read(fixture, op).await,
    };
    Some(answer)
}

async fn read(fixture: &Fixture, op: &Value) -> Result<Value, Failure> {
    let items = &fixture.items;
    let (workspace, key) = (text(op, "workspace"), text(op, "key"));
    match text(op, "op") {
        "get" => items.get_work_item(text(op, "item")).await.map(|w| views::item(&w)),
        "list" => items.list_work_items_page(filter(op)).await.map(|p| views::page(&p)),
        "walk" => {
            let mut filter = filter(op);
            let mut pages = Vec::new();
            loop {
                let page = items.list_work_items_page(filter.clone()).await?;
                pages.push(views::page(&page));
                filter.cursor = page.next_cursor;
                if filter.cursor.is_empty() {
                    return Ok(Value::Array(pages));
                }
            }
        }
        "topic" => items.topic_snapshot().await.map(|t| views::topic(&t)),
        "changes" => match items.changes_since(u64::try_from(number(op, "after")).unwrap()).await {
            Ok(changes) => Ok(views::changes(&changes)),
            Err(ChangesError::Failed(failure)) => Err(failure),
            Err(ChangesError::TooOld) => panic!("the vectors keep the whole journal"),
        },
        "board" => items.get_board(workspace).await.map(|b| views::board(&b)),
        "find_local" => items.find_local_by_key(workspace, key).await.map(|r| views::refs(&r)),
        "find_jira" => items.find_jira_by_key(key).await.map(|r| views::refs(&r)),
        "known" => items.known_projects(&[key.to_owned()]).await.map(|known| {
            let asked = op["roots"].as_array().unwrap().iter().map(|project| project.as_str().unwrap());
            asked.map(|project| (project.to_owned(), Value::Bool(known.has(project)))).collect()
        }),
        other => panic!("unknown operation {other}"),
    }
}

/// Makes the calls and requires Go's answer to each.
async fn run(fixture: &Fixture, ops: &Value) {
    for (at, op) in ops.as_array().unwrap().iter().enumerate() {
        let expected = (text(op, "error"), &op["result"]);
        let Some(answer) = call(fixture, &expand(op)).await else {
            assert!(expected.0.starts_with("invalid_argument: "), "call {at} {op}");
            continue;
        };
        let (error, result) = match answer {
            Ok(result) => (String::new(), result),
            Err(failure) => (failure.to_string(), Value::Null),
        };
        assert_eq!((error.as_str(), &result), expected, "call {at} {}", op["op"]);
    }
}

fn go_store() -> Value {
    serde_json::from_str(GO_STORE).unwrap()
}

#[tokio::test]
async fn the_same_calls_get_the_answers_go_gives_and_leave_its_rows() {
    let go = go_store();
    let fixture = Fixture::unlocked().await;
    run(&fixture, &go["ops"]).await;
    let rows = fixture.rows().await;
    assert_eq!(without_sealed_bytes(&rows), without_sealed_bytes(&go["rows"]));
    run(&fixture, &go["reads"]).await;
    check_rust_vectors(&rows);
}

#[tokio::test]
async fn a_database_go_wrote_reads_the_same() {
    let go = go_store();
    let fixture = Fixture::unlocked().await;
    fixture.load_rows(go["rows"].clone()).await;
    run(&fixture, &go["reads"]).await;
    fixture.vault.lock();
    run(&fixture, &go["locked_reads"]).await;
}

/// The counted nonces make the sealed bytes the same on every run.
fn check_rust_vectors(rows: &Value) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/rust_store.json");
    let current = json!({ "rows": rows });
    if std::env::var_os("UPDATE_RUST_VECTORS").is_some() {
        std::fs::write(path, format!("{}\n", serde_json::to_string_pretty(&current).unwrap())).unwrap();
        return;
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(stored == current, "testdata/rust_store.json is out of date: run with UPDATE_RUST_VECTORS=1");
}

#[tokio::test]
async fn another_key_a_changed_byte_and_another_record_do_not_open() {
    let go = go_store();
    let other_key = Fixture::unconfigured();
    other_key.load_rows(go["rows"].clone()).await;
    other_key.set_up_another_key().await;
    let failure = other_key.items.get_work_item("id-1").await.unwrap_err();
    assert!(!failure.to_string().contains("Tiếng"));
    other_key.items.list_work_items_page(ListFilter::default()).await.unwrap_err();
    other_key.items.topic_snapshot().await.unwrap_err();
    // Nothing sealed is read by a lookup: the other key is not asked.
    assert_eq!(other_key.items.find_jira_by_key("AB-1").await.unwrap().len(), 1);

    let fixture = Fixture::unlocked().await;
    fixture.load_rows(go["rows"].clone()).await;
    fixture.items.get_work_item("id-1").await.unwrap();
    fixture.items.get_work_item("id-2").await.unwrap();
    // The title of one item under the id of another.
    fixture.sql("UPDATE work_items SET sealed = (SELECT sealed FROM work_items WHERE item_id = 'id-1') WHERE item_id = 'id-2'").await;
    fixture.items.get_work_item("id-2").await.unwrap_err();
    fixture.sql("UPDATE work_item_snapshots SET sealed = x'7b7d'").await;
    fixture.items.get_work_item("id-3").await.unwrap_err();
}

#[tokio::test]
async fn without_a_keyring_only_metadata_is_read_and_nothing_is_sealed() {
    let go = go_store();
    let fixture = Fixture::unconfigured();
    fixture.load_rows(go["rows"].clone()).await;
    let item = fixture.items.get_work_item("id-1").await.unwrap();
    assert!(item.vault_locked && item.title.is_empty() && item.steps.is_empty() && item.note.is_none());
    assert!(!item.links.is_empty() && !item.roots.is_empty());
    let input = CreateLocalInput { workspace_id: "ws-1".into(), title: "t".into(), ..Default::default() };
    assert_eq!(fixture.items.create_local_item(input).await.unwrap_err().to_string(), "failed_precondition: vault is locked");
}
