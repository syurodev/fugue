//! A file name a transcript shows, looked up over the socket with the message and the records of the real store
//! and the vault of the host (FUG-710).

use std::sync::Arc;

use fugue_platform::redact::Secret;
use fugue_vendorstore::{Event, Item, ItemMetadata, Session};
use serde_json::{json, Value};

use super::callers::answered;
use super::memory_rpc::{accepted, workspace};
use super::*;
use crate::services::transcript::Scan;

const WORKSPACES: &str = "fugue.workspace.v1.WorkspaceService/";
const NAME: &str = "2026-12-31-example.md";
const APP: &str = "CLIENT_KIND_APP";

async fn record(host: &Host, at: i64, id: &str, kind: &str, content: Value) -> i64 {
    record_as(host, at, id, kind, content, ItemMetadata::default()).await
}

async fn record_as(host: &Host, at: i64, id: &str, kind: &str, content: Value, metadata: ItemMetadata) -> i64 {
    let item = Item {
        id: id.to_owned(),
        turn_id: "t".to_owned(),
        kind: kind.to_owned(),
        content: Some(Secret::new(content.to_string().into_bytes())),
        metadata,
        ..Item::default()
    };
    let event = Event { item: Some(item), ..Event::new("TranscriptItemRecorded") };
    host.core.transcripts.records().append("s", at, event).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_named_file_is_found_by_what_the_session_says_of_it() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let session = Session {
        id: "s".to_owned(),
        vendor: "claude".to_owned(),
        account_id: "account".to_owned(),
        role: "lead".to_owned(),
        state: "starting".to_owned(),
        workspace_id: id.clone(),
        ..Session::default()
    };
    host.core.transcripts.records().create_session(session).await.unwrap();
    host.core.workspaces.serve_named(Arc::clone(&host.core.transcripts));
    let started = Event { turn_id: "t".to_owned(), ..Event::new("VendorTurnStarted") };
    let from = host.core.transcripts.records().snapshot("s").await.unwrap().last_sequence;
    let mut at = host.core.transcripts.records().append("s", from, started).await.unwrap();

    let repo = std::fs::canonicalize(host.path("repo")).unwrap();
    std::fs::write(repo.join(".gitignore"), "kept/\n").unwrap();
    for file in ["some-service/docs/plans", "kept/read", "kept/changed", "kept/shell", "kept/other"] {
        std::fs::create_dir_all(repo.join(file)).unwrap();
    }
    std::fs::write(repo.join("some-service/docs/plans").join(NAME), "plan").unwrap();
    for (folder, name) in [("read", "read.md"), ("changed", "changed.md"), ("shell", "shell.md")] {
        std::fs::write(repo.join("kept").join(folder).join(name), "x").unwrap();
    }

    let text = format!("The file is in `some-service/docs/plans/`: the plan is `{NAME}`.");
    at = record(&host, at, "answer", "assistant_message", json!({ "Text": text })).await;
    let read = json!({ "file_path": repo.join("kept/read/read.md") }).to_string();
    at = record(&host, at, "read", "tool_call", json!({ "Title": "Read", "Input": read, "Output": "" })).await;
    let changed = json!({ "Path": "kept/changed/changed.md", "OldPath": "", "Diff": "" });
    at = record(&host, at, "change", "file_change", changed).await;
    let diff = json!({ "Files": [{ "Path": "kept/shell/shell.md", "Change": "added", "Added": 1, "Removed": 0 }], "Skipped": 0 });
    record(&host, at, "diff", "turn_diff", diff).await;

    let ask = |name: &str, workspace: &str| {
        let named = json!({ "sessionId": "s", "itemId": "answer", "rootName": "repo" });
        json!({ "workspaceId": workspace, "query": name, "named": named })
    };
    let found = async |name: &str| {
        let answer = accepted(&host, WORKSPACES, "FindWorkspaceFiles", &ask(name, &id)).await;
        let files = answer["files"].as_array().cloned().unwrap_or_default();
        files.iter().map(|file| file["path"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    // The folder of the message, then what a tool read, what a change and what a turn's own diff recorded.
    assert_eq!(found(NAME).await, [format!("some-service/docs/plans/{NAME}")]);
    assert_eq!(found("read.md").await, ["kept/read/read.md"]);
    assert_eq!(found("changed.md").await, ["kept/changed/changed.md"]);
    assert_eq!(found("shell.md").await, ["kept/shell/shell.md"]);
    assert!(found("missing.md").await.is_empty());
    // A scan that stops with older items unread says so: the four records above, newest first.
    let scan = async |reach: (usize, usize)| {
        let until = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        let (paths, scan) = host.core.transcripts.named_scan("s", "read.md", until, reach).await.unwrap();
        (paths.len(), scan)
    };
    assert_eq!(scan((1, 2)).await, (0, Scan::Older));
    assert_eq!(scan((1, 3)).await, (1, Scan::Older));
    assert_eq!(scan((1, 4)).await, (1, Scan::Whole));
    assert_eq!(scan((8, 500)).await, (1, Scan::Whole));
    // Only a reply's words name folders, a subagent's among them: its rows are items of the session.
    std::fs::create_dir_all(repo.join("kept/deep/er")).unwrap();
    std::fs::write(repo.join("kept/deep/er/nested.md"), "x").unwrap();
    let said = json!({ "Text": "It is `nested.md` in `kept/deep/er/`." });
    let at = host.core.transcripts.records().snapshot("s").await.unwrap().last_sequence;
    let at = record(&host, at, "thought", "reasoning", said.clone()).await;
    let run = ItemMetadata { task_id: "run".to_owned(), ..ItemMetadata::default() };
    record_as(&host, at, "subagent-reply", "assistant_message", said, run).await;
    let by = async |item: &str| {
        let mut asked = ask("nested.md", &id);
        asked["named"]["itemId"] = json!(item);
        let answer = accepted(&host, WORKSPACES, "FindWorkspaceFiles", &asked).await;
        answer["files"].as_array().map_or(0, Vec::len)
    };
    assert_eq!((by("thought").await, by("subagent-reply").await), (0, 1));
    // A row the store does not hold names no folders: the path as written still opens.
    let mut unstored = ask("kept/read/read.md", &id);
    unstored["named"]["itemId"] = json!("no-such-row");
    let answer = accepted(&host, WORKSPACES, "FindWorkspaceFiles", &unstored).await;
    assert_eq!(answer["files"][0]["path"], "kept/read/read.md");

    let call = async |request: Value| {
        let method = format!("{WORKSPACES}FindWorkspaceFiles");
        answered(&host, APP, &method, &request.to_string()).await.0
    };
    assert_eq!(call(ask(&"n".repeat(257), &id)).await, "invalid_argument");
    let other = accepted(&host, WORKSPACES, "CreateWorkspace", &json!({ "name": "other" })).await;
    let other = other["workspace"]["id"].as_str().unwrap().to_owned();
    assert_eq!(call(ask(NAME, &other)).await, "not_found", "another workspace was searched for this session");
    app.lock(vaultpb::LockRequest::default()).await.unwrap();
    assert_eq!(call(ask(NAME, &id)).await, "failed_precondition");
    drop(app);
    host.stop().await;
}
