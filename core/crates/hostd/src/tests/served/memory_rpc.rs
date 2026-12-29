//! The memory service over the socket: what a list filters by, and which writes are refused
//! and in which words.

use base64::Engine as _;
use serde_json::{json, Value};

use super::callers::answered;
use super::refusals::{all_are_refused, Refusal};
use super::*;

const APP: &str = "CLIENT_KIND_APP";
const CLI: &str = "CLIENT_KIND_CLI";
const TUI: &str = "CLIENT_KIND_TUI";
const MEMORY: &str = "fugue.memory.v1.MemoryService/";
const WORKSPACES: &str = "fugue.workspace.v1.WorkspaceService/";

/// The body of an accepted call.
pub(super) async fn accepted(host: &Host, service: &str, method: &str, request: &Value) -> Value {
    let (code, answer) = answered(host, APP, &format!("{service}{method}"), &request.to_string()).await;
    assert_eq!(code, "ok", "{method}: {answer}");
    let body = &answer[answer.find('{').unwrap()..=answer.rfind('}').unwrap()];
    serde_json::from_str(body).unwrap_or_else(|err| panic!("{method}: {err}: {answer}"))
}

/// A workspace with the root `repo`, holding one file.
pub(super) async fn workspace(host: &Host) -> String {
    let repo = host.dir.join("repo");
    fs::DirBuilder::new().mode(0o700).create(&repo).unwrap();
    fs::write(repo.join("a.txt"), "alpha\n").unwrap();
    let made = accepted(host, WORKSPACES, "CreateWorkspace", &json!({ "name": "memory" })).await;
    let (id, hash) = (made["workspace"]["id"].clone(), made["workspace"]["configHash"].clone());
    let root = json!({ "id": id, "name": "repo", "path": repo, "access": "rw", "expectedHash": hash });
    accepted(host, WORKSPACES, "AddRoot", &root).await;
    id.as_str().unwrap().to_owned()
}

fn note(workspace: &str, kind: &str, label: &str) -> Value {
    json!({ "workspaceId": workspace, "op": "WRITE_ENTRY_OP_ADD", "kind": kind, "label": label,
            "summary": "A note for the refusals." })
}

/// The labels a list with `filter` gives, in order of their names.
async fn labels(host: &Host, workspace: &str, filter: Value) -> Vec<String> {
    let mut request = filter;
    request["workspaceId"] = json!(workspace);
    let listed = accepted(host, MEMORY, "ListEntries", &request).await;
    let mut labels: Vec<String> = listed["entries"]
        .as_array()
        .map(|entries| entries.iter().map(|entry| entry["label"].as_str().unwrap().to_owned()).collect())
        .unwrap_or_default();
    labels.sort();
    labels
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_gives_the_kind_the_author_and_the_verification_asked_for() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    accepted(&host, MEMORY, "WriteEntry", &note(&id, "MEMORY_KIND_FACT", "a fact")).await;
    accepted(&host, MEMORY, "WriteEntry", &note(&id, "MEMORY_KIND_NOTE", "a note")).await;

    let rows: [(Value, &[&str]); 6] = [
        (json!({}), &["a fact", "a note"]),
        (json!({ "kind": "MEMORY_KIND_FACT" }), &["a fact"]),
        // What the user writes is verified as it is written.
        (json!({ "verified": true }), &["a fact", "a note"]),
        (json!({ "verified": false }), &[]),
        (json!({ "author": "MEMORY_AUTHOR_USER" }), &["a fact", "a note"]),
        (json!({ "author": "MEMORY_AUTHOR_AGENT" }), &[]),
    ];
    for (filter, expected) in rows {
        assert_eq!(labels(&host, &id, filter.clone()).await, expected, "{filter}");
    }
    let unknown =
        |filter: &str, message| (MEMORY, "ListEntries", format!(r#"{{"workspaceId":"{id}",{filter}}}"#), "invalid_argument", message);
    all_are_refused(
        &host,
        CLI,
        vec![
            unknown(r#""kind":99"#, "unknown memory kind"),
            unknown(r#""author":99"#, "unknown memory author"),
            unknown(r#""validity":99"#, "unknown memory validity"),
        ],
    )
    .await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_request_does_nothing() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let empty = |(method, message)| (MEMORY, method, "{}".to_owned(), "invalid_argument", message);
    let methods = [
        ("ListEntries", "workspace_id is required"),
        ("SearchEntries", "workspace_id is required"),
        ("GetEntry", "either id or label is required"),
        ("GetEntryHistory", "workspace_id and entry_id are required"),
        ("WriteEntry", "op is required"),
        ("VerifyEntry", "workspace_id and id are required"),
        ("RestoreEntry", "workspace_id and id are required"),
        ("ExportMemory", "workspace_id is required"),
    ];
    all_are_refused(&host, CLI, methods.map(empty).to_vec()).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_would_store_what_it_must_not_is_refused() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let kept = accepted(&host, MEMORY, "WriteEntry", &note(&id, "MEMORY_KIND_NOTE", "house style")).await;
    let kept = kept["entry"]["id"].clone();
    // A token shape the scanner knows, made here so that no file holds one.
    let secret = format!("ghp_{}", "a1B2".repeat(9));
    let invalidate = json!({ "op": "WRITE_ENTRY_OP_INVALIDATE", "id": kept, "expectedRevision": "1" });
    let mut with_secret = invalidate.clone();
    with_secret["reason"] = json!(secret);
    let anchor = |root: &str, path: &str| json!({ "anchors": [{ "rootName": root, "relPath": path }] });
    // Each is the accepted write with these fields in place of its own.
    let secret_found = "memory entry contains a detected secret (github-token)";
    let anchor_refused = "hash workspace anchor";
    let cases: Vec<(Value, &str, &str)> = vec![
        (json!({ "op": null }), "invalid_argument", "op is required"),
        (json!({ "op": 99 }), "invalid_argument", "op is required"),
        (json!({ "kind": null }), "invalid_argument", "kind is required"),
        (json!({ "kind": 99 }), "invalid_argument", "unknown memory kind"),
        (json!({ "workspaceId": " " }), "invalid_argument", "workspace_id is required"),
        (json!({ "label": "" }), "invalid_argument", "memory label is required"),
        (json!({ "label": "a ".repeat(100) }), "resource_exhausted", "memory label exceeds 128 characters"),
        (json!({ "label": "house style" }), "already_exists", "a valid memory entry with this label already exists in the workspace"),
        (json!({ "summary": "" }), "invalid_argument", "memory summary is required"),
        (json!({ "body": "a ".repeat(9000) }), "resource_exhausted", "memory body exceeds size limit"),
        (json!({ "keywords": [" "] }), "invalid_argument", "memory keyword must not be empty"),
        (json!({ "keywords": ["a".repeat(500)] }), "resource_exhausted", "memory keyword exceeds 40 characters"),
        (json!({ "keywords": (["a", "b", "c"].repeat(20)) }), "resource_exhausted", "memory keywords exceed 20 entries"),
        (
            json!({ "summary": "Chúng ta luôn luôn chạy kiểm thử trước khi đẩy mã lên kho chung." }),
            "invalid_argument",
            "memory entry exceeds the non-English prose threshold (C-08)",
        ),
        (json!({ "label": secret }), "invalid_argument", secret_found),
        (json!({ "summary": format!("The token is {secret}") }), "invalid_argument", secret_found),
        (json!({ "body": format!("token: {secret}") }), "invalid_argument", secret_found),
        (json!({ "keywords": [secret] }), "invalid_argument", secret_found),
        (json!({ "body": "password = correct-horse-9-battery" }), "invalid_argument", "memory entry contains a detected secret (assigned)"),
        (anchor("none", "a.txt"), "invalid_argument", anchor_refused),
        (anchor("repo", "../f/config.toml"), "permission_denied", anchor_refused),
        (anchor("repo", "none"), "not_found", anchor_refused),
        (json!({ "op": "WRITE_ENTRY_OP_UPDATE", "id": "none", "expectedRevision": "1" }), "not_found", "workspace memory entry not found"),
        (invalidate, "invalid_argument", "invalidation reason is required"),
        (with_secret, "invalid_argument", secret_found),
        (json!({ "body": "a".repeat(256 << 10) }), "resource_exhausted", "request body size exceeds limit 262149"),
    ];
    let rows: Vec<Refusal> = cases
        .into_iter()
        .map(|(fields, code, message)| {
            let mut request = note(&id, "MEMORY_KIND_NOTE", "a new one");
            for (name, value) in fields.as_object().unwrap() {
                request[name] = value.clone();
            }
            (MEMORY, "WriteEntry", request.to_string(), code, message)
        })
        .collect();
    all_are_refused(&host, TUI, rows).await;
    assert_eq!(labels(&host, &id, json!({})).await, ["house style"]);
    // As the Go host: a write without anchors does not ask whether the workspace exists.
    let elsewhere = note("none", "MEMORY_KIND_NOTE", "a new one").to_string();
    assert_eq!(answered(&host, TUI, &format!("{MEMORY}WriteEntry"), &elsewhere).await.0, "ok");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_write_is_one_event_of_the_memory_topic() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let memory = "fugue.memory.v1.MemoryService/";
    let stream = super::topics::subscribe(&host, r#"{"topic":"memory"}"#).await;
    let write = json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_ADD", "kind": "MEMORY_KIND_NOTE", "label": "one", "summary": "s" });
    let added = accepted(&host, memory, "WriteEntry", &write).await;
    let entry = added["entry"]["id"].clone();
    let mut update = write.clone();
    update["op"] = json!("WRITE_ENTRY_OP_UPDATE");
    update["id"] = entry.clone();
    update["expectedRevision"] = json!("1");
    update["summary"] = json!("t");
    accepted(&host, memory, "WriteEntry", &update).await;
    let invalidate = json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_INVALIDATE", "id": entry, "expectedRevision": "2", "reason": "old" });
    accepted(&host, memory, "WriteEntry", &invalidate).await;
    let restore = json!({ "workspaceId": id, "id": entry, "restoreRevision": "1", "expectedRevision": "3" });
    accepted(&host, memory, "RestoreEntry", &restore).await;
    let verify = json!({ "workspaceId": id, "id": entry, "expectedRevision": "4" });
    let verified = accepted(&host, memory, "VerifyEntry", &verify).await;
    assert_eq!((&verified["entry"]["revision"], &verified["entry"]["verified"]), (&json!("5"), &json!(true)));

    // An import into another workspace: one event for each entry it writes.
    let second = json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_ADD", "kind": "MEMORY_KIND_FACT", "label": "two", "summary": "s" });
    accepted(&host, memory, "WriteEntry", &second).await;
    let export = accepted(&host, memory, "ExportMemory", &json!({ "workspaceId": id })).await;
    let other = accepted(&host, WORKSPACES, "CreateWorkspace", &json!({ "name": "other" })).await["workspace"]["id"].clone();
    // Under other ids: an id belongs to the one workspace that has it.
    let base64 = &base64::engine::general_purpose::STANDARD;
    let mut file = String::from_utf8(base64.decode(export["content"].as_str().unwrap()).unwrap()).unwrap();
    let ids: Vec<String> = file.lines().filter_map(|line| line.strip_prefix("id: ")).map(str::to_owned).collect();
    for (at, old) in ids.iter().enumerate() {
        file = file.replace(old, &format!("0198f000-0000-7000-8000-{at:012}"));
    }
    let content = json!({ "workspaceId": other, "content": base64.encode(file) });
    let preview = accepted(&host, memory, "PreviewImport", &content).await;
    let apply = json!({ "workspaceId": other, "previewId": preview["previewId"] });
    let applied = accepted(&host, memory, "ApplyImport", &apply).await;
    assert_eq!(applied["written"].as_array().map(Vec::len), Some(2), "{applied}");

    accepted(&host, "fugue.host.v1.HostService/", "Shutdown", &json!({ "commandId": "s" })).await;
    let messages = super::topics::messages(stream).await;
    let state = super::topics::decoded(&messages[0]["snapshot"]["state"]);
    assert_eq!(state, json!({ "unverified": {} }));
    let told: Vec<Value> = super::topics::events(&messages)
        .into_iter()
        .map(|(sequence, kind, payload)| {
            assert_eq!(kind, "MemoryEntryWritten");
            json!([sequence, payload["op"], payload["revision"], payload["author"], payload["workspace_id"] == id.as_str()])
        })
        .collect();
    let want = json!([
        [1, "add", 1, "user", true],
        [2, "update", 2, "user", true],
        [3, "invalidate", 3, "user", true],
        [4, "restore", 4, "user", true],
        [5, "verify", 5, "user", true],
        [6, "add", 1, "user", true],
        [7, "add", 1, "user", false],
        [8, "add", 1, "user", false],
    ]);
    assert_eq!(json!(told), want);
    drop(app);
    host.stop().await;
}
