//! The reads of the memory over the socket: what a search filters by, an entry by its id and by
//! its label, its history and the exported file, each with what a client shows of it.

use base64::Engine as _;
use fugue_memory::{AddInput, Author, Kind, Provenance};
use serde_json::{json, Value};

use super::memory_rpc::{accepted, workspace};
use super::*;

const MEMORY: &str = "fugue.memory.v1.MemoryService/";

/// The labels a search for `vault` with `filter` finds, in order of their names.
async fn found(host: &Host, workspace: &str, filter: Value) -> Vec<String> {
    let mut request = filter;
    request["workspaceId"] = json!(workspace);
    request["query"] = json!("vault");
    let answer = accepted(host, MEMORY, "SearchEntries", &request).await;
    let results = answer["results"].as_array().cloned().unwrap_or_default();
    let mut labels: Vec<String> = results.iter().map(|entry| entry["label"].as_str().unwrap().to_owned()).collect();
    labels.sort();
    labels
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_an_entry_its_history_and_the_export_say_what_was_written() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let write = |kind: &str, label: &str| {
        json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_ADD", "kind": kind, "label": label,
                "summary": format!("{label} and the vault"), "body": "the vault seals it", "keywords": ["seal"] })
    };
    let alpha = accepted(&host, MEMORY, "WriteEntry", &write("MEMORY_KIND_FACT", "alpha")).await["entry"].clone();
    let beta = accepted(&host, MEMORY, "WriteEntry", &write("MEMORY_KIND_NOTE", "beta")).await["entry"].clone();
    let old = accepted(&host, MEMORY, "WriteEntry", &write("MEMORY_KIND_NOTE", "old")).await["entry"].clone();
    // An agent's entry is not verified.
    let gamma = AddInput {
        workspace_id: id.clone(),
        kind: Some(Kind::Note),
        label: "gamma".to_owned(),
        summary: "gamma and the vault".to_owned(),
        body: String::new(),
        keywords: Vec::new(),
        anchors: Vec::new(),
        author: Author::Agent,
        provenance: Provenance { principal: "session".to_owned(), ..Provenance::default() },
    };
    host.core.memory.store().add(gamma).await.unwrap();
    let invalidate = |entry: &Value, by: &Value| {
        json!({ "workspaceId": id, "op": "WRITE_ENTRY_OP_INVALIDATE", "id": entry["id"], "expectedRevision": "1",
                "reason": "gone", "supersededBy": by })
    };
    accepted(&host, MEMORY, "WriteEntry", &invalidate(&beta, &json!(""))).await;
    accepted(&host, MEMORY, "WriteEntry", &invalidate(&old, &alpha["id"])).await;

    assert_eq!(found(&host, &id, json!({})).await, ["alpha", "gamma"]);
    assert_eq!(found(&host, &id, json!({ "includeInvalid": true })).await, ["alpha", "beta", "gamma", "old"]);
    // Asking for what is not valid is asking to see it.
    assert_eq!(found(&host, &id, json!({ "validity": "MEMORY_VALIDITY_INVALID" })).await, ["beta"]);
    assert_eq!(found(&host, &id, json!({ "validity": "MEMORY_VALIDITY_SUPERSEDED" })).await, ["old"]);
    assert_eq!(found(&host, &id, json!({ "kind": "MEMORY_KIND_FACT" })).await, ["alpha"]);
    assert_eq!(found(&host, &id, json!({ "author": "MEMORY_AUTHOR_AGENT" })).await, ["gamma"]);
    assert_eq!(found(&host, &id, json!({ "verified": false })).await, ["gamma"]);
    assert_eq!(found(&host, &id, json!({ "verified": true })).await, ["alpha"]);
    assert_eq!(found(&host, &id, json!({ "limit": 1 })).await.len(), 1);

    let search = json!({ "workspaceId": id, "query": "alpha" });
    let result = accepted(&host, MEMORY, "SearchEntries", &search).await["results"][0].clone();
    for (field, value) in [
        ("id", alpha["id"].clone()),
        ("label", json!("alpha")),
        ("kind", json!("MEMORY_KIND_FACT")),
        ("summary", json!("alpha and the vault")),
        ("author", json!("MEMORY_AUTHOR_USER")),
        ("verified", json!(true)),
        ("freshness", json!("MEMORY_FRESHNESS_UNKNOWN")),
        ("revision", json!("1")),
    ] {
        assert_eq!(result[field], value, "{field}: {result}");
    }
    assert!(result["snippet"].as_str().is_some_and(|snippet| !snippet.is_empty()), "{result}");
    assert!(result["score"].as_f64().is_some_and(|score| score > 0.0), "{result}");

    // Words that no entry holds all of: the fallback answers, and says so.
    let typo = json!({ "workspaceId": id, "query": "vault zzzzabsent" });
    let near = accepted(&host, MEMORY, "SearchEntries", &typo).await;
    assert_eq!((&near["approximate"], &near["results"][0]["approximate"]), (&json!(true), &json!(true)), "{near}");

    for by in [json!({ "workspaceId": id, "id": alpha["id"] }), json!({ "workspaceId": id, "label": "alpha" })] {
        let entry = accepted(&host, MEMORY, "GetEntry", &by).await["entry"].clone();
        // Both sides are made by the same code, so these two are held against what was written.
        assert_eq!((&entry["keywords"], &entry["workspaceId"]), (&json!(["seal"]), &json!(id)), "{entry}");
        for field in ["id", "label", "kind", "summary", "body", "author", "verified", "revision"] {
            assert_eq!(entry[field], alpha[field], "{field}: {entry}");
        }
        assert_eq!((&entry["body"], &entry["provenance"]["principal"]), (&json!("the vault seals it"), &json!("app")));
        assert_eq!(entry["validity"], "MEMORY_VALIDITY_VALID");
    }

    let asked = json!({ "workspaceId": id, "entryId": old["id"] });
    let history = accepted(&host, MEMORY, "GetEntryHistory", &asked).await["history"].clone();
    let steps: Vec<Value> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|step| json!([step["op"], step["revision"], step["label"], step["validity"], step["invalidReason"], step["supersededBy"]]))
        .collect();
    let want = json!([
        ["MEMORY_OPERATION_ADD", "1", "old", "MEMORY_VALIDITY_VALID", null, null],
        ["MEMORY_OPERATION_INVALIDATE", "2", "old", "MEMORY_VALIDITY_SUPERSEDED", "gone", alpha["id"]],
    ]);
    assert_eq!(json!(steps), want);
    for step in history.as_array().unwrap() {
        assert_eq!((&step["entryId"], &step["body"]), (&old["id"], &json!("the vault seals it")), "{step}");
        assert!(step["historyId"].is_string() && step["writtenAt"].is_string(), "{step}");
    }

    let exported = accepted(&host, MEMORY, "ExportMemory", &json!({ "workspaceId": id })).await;
    let file = base64::engine::general_purpose::STANDARD.decode(exported["content"].as_str().unwrap()).unwrap();
    let file = String::from_utf8(file).unwrap();
    assert!(file.starts_with("---\nformat: fugue-memory/1\nworkspace: memory\n"), "{file}");
    for label in ["alpha", "beta", "gamma", "old"] {
        assert!(file.contains(&format!("\n## {label}\n")), "no {label} in {file}");
    }
    drop(app);
    host.stop().await;
}
