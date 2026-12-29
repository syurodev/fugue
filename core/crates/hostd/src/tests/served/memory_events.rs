//! The `memory` topic over the socket: what each write tells, and what a new subscriber is told.

use std::sync::Arc;

use fugue_memory::{AgentSession, AgentTools, ToolName};
use fugue_platform::ids::OsRandom;
use serde_json::{json, Value};

use super::memory_rpc::{accepted, base64, workspace};
use super::*;

const MEMORY: &str = "fugue.memory.v1.MemoryService/";
const WORKSPACES: &str = "fugue.workspace.v1.WorkspaceService/";

#[tokio::test(flavor = "multi_thread")]
async fn every_write_is_one_event_of_the_memory_topic() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    // What an agent wrote waits to be verified: a subscriber is told how many do.
    let session = AgentSession { id: "s1".to_owned(), role: "lead".to_owned(), workspace_id: id.clone() };
    let tools = AgentTools::new(host.core.memory.store().clone(), Arc::new(OsRandom));
    let write = json!({ "op": "add", "kind": "note", "label": "waiting", "summary": "s" }).to_string();
    tools.run(&session, ToolName::Write, &write).await.unwrap_or_else(|_| panic!("the write of an agent was refused"));

    let mut stream = super::topics::subscribe(&host, r#"{"topic":"memory"}"#).await;
    let mut events = 0;
    let mut told = async || {
        events += 1;
        stream.arrived(events).await;
    };
    let write = json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_ADD", "kind": "MEMORY_KIND_NOTE", "label": "one", "summary": "s" });
    let added = accepted(&host, MEMORY, "WriteEntry", &write).await;
    told().await;
    let entry = added["entry"]["id"].clone();
    let mut update = write.clone();
    update["op"] = json!("WRITE_ENTRY_OP_UPDATE");
    update["id"] = entry.clone();
    update["expectedRevision"] = json!("1");
    update["summary"] = json!("t");
    accepted(&host, MEMORY, "WriteEntry", &update).await;
    told().await;
    let invalidate = json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_INVALIDATE", "id": entry, "expectedRevision": "2", "reason": "old" });
    accepted(&host, MEMORY, "WriteEntry", &invalidate).await;
    told().await;
    let restore = json!({ "workspaceId": id, "id": entry, "restoreRevision": "1", "expectedRevision": "3" });
    accepted(&host, MEMORY, "RestoreEntry", &restore).await;
    told().await;
    let verify = json!({ "workspaceId": id, "id": entry, "expectedRevision": "4" });
    let verified = accepted(&host, MEMORY, "VerifyEntry", &verify).await;
    assert_eq!((&verified["entry"]["revision"], &verified["entry"]["verified"]), (&json!("5"), &json!(true)));
    told().await;

    // An import into another workspace: one event for each entry it writes.
    let second = json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_ADD", "kind": "MEMORY_KIND_FACT", "label": "two", "summary": "s" });
    let second = accepted(&host, MEMORY, "WriteEntry", &second).await["entry"]["id"].clone();
    told().await;
    let export = accepted(&host, MEMORY, "ExportMemory", &json!({ "workspaceId": id })).await;
    let other = accepted(&host, WORKSPACES, "CreateWorkspace", &json!({ "name": "other" })).await["workspace"]["id"].clone();
    // Under other ids: an id belongs to the one workspace that has it.
    use base64::Engine as _;
    let decoded = base64::engine::general_purpose::STANDARD.decode(export["content"].as_str().unwrap()).unwrap();
    let mut file = String::from_utf8(decoded).unwrap();
    let ids: Vec<String> = file.lines().filter_map(|line| line.strip_prefix("id: ")).map(str::to_owned).collect();
    for (at, old) in ids.iter().enumerate() {
        file = file.replace(old, &format!("0198f000-0000-7000-8000-{at:012}"));
    }
    let content = json!({ "workspaceId": other, "content": base64(file) });
    let preview = accepted(&host, MEMORY, "PreviewImport", &content).await;
    let apply = json!({ "workspaceId": other, "previewId": preview["previewId"] });
    let applied = accepted(&host, MEMORY, "ApplyImport", &apply).await;
    let written = applied["written"].as_array().unwrap();
    assert_eq!(written.len(), 3, "{applied}");

    accepted(&host, "fugue.host.v1.HostService/", "Shutdown", &json!({ "commandId": "s" })).await;
    let messages = super::topics::messages(stream).await;
    let state = super::topics::decoded(&messages[0]["snapshot"]["state"]);
    assert_eq!(state, json!({ "unverified": { id.clone(): 1 } }));
    let told: Vec<Value> = super::topics::events(&messages)
        .into_iter()
        .map(|(sequence, kind, payload)| {
            assert_eq!(kind, "MemoryEntryWritten");
            json!([sequence, payload])
        })
        .collect();
    // The whole of each event: it names the entry and counts, and never holds its text.
    let event = |sequence: u64, entry: &Value, op: &str, revision: u64, author: &str, workspace: &Value| {
        let payload = json!({ "entry_id": entry, "workspace_id": workspace, "revision": revision, "author": author,
                              "op": op, "unverified_count": 1 });
        json!([sequence, payload])
    };
    let (first, imported) = (json!(id), |at: usize| written[at]["id"].clone());
    // Entries made in one millisecond have no order of their own: the agent's is known by its
    // label.
    assert_eq!(written.iter().filter(|entry| entry["label"] == "waiting").count(), 1, "{applied}");
    let author = |at: usize| if written[at]["label"] == "waiting" { "agent" } else { "user" };
    let want = [
        event(2, &entry, "add", 1, "user", &first),
        event(3, &entry, "update", 2, "user", &first),
        event(4, &entry, "invalidate", 3, "user", &first),
        event(5, &entry, "restore", 4, "user", &first),
        event(6, &entry, "verify", 5, "user", &first),
        event(7, &second, "add", 1, "user", &first),
        // The import writes them with the author of the file.
        event(8, &imported(0), "add", 1, author(0), &other),
        event(9, &imported(1), "add", 1, author(1), &other),
        event(10, &imported(2), "add", 1, author(2), &other),
    ];
    assert_eq!(told, want);
    drop(app);
    host.stop().await;
}
