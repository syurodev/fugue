//! What a model reads when the vault protects a value: every field is masked before it is cut or
//! escaped, and a search answers as if the value had never been there.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_platform::ids::OsRandom;
use serde_json::json;

use super::{anchor, note, Harness};
use crate::{AgentSession, AgentTools, Author, InvalidateInput, Kind, Memory, Provenance, ToolName};

/// Quotes and backslashes, which an escaped field writes differently.
const SECRET: &str = r#"Zq8"vK3\Jx5"mW7\pT"#;
/// As long, and nothing alike.
const OTHER: &str = r#"Hd2"nB6\Ly9"cF4\gR"#;
/// What of [`SECRET`] would still read however a field was cut or escaped.
const PIECES: [&str; 5] = ["Zq8", "vK3", "Jx5", "mW7", "pT"];

fn masking(memory: &Memory, secret: &'static str) -> Memory {
    memory.masking_with(Arc::new(move |text: &str| text.replace(secret, "[secret:vault]")))
}

/// A workspace that holds `secret` in every field a model reads, also across the places where one
/// is cut. The ids of its entries.
async fn holding(secret: &str) -> (Harness, Vec<String>) {
    let harness = Harness::new();
    harness.file(secret, &format!("dir/{secret}"), "content");
    let mut everywhere = note("ws-1", &format!("label {secret}"));
    everywhere.summary = format!("key {secret} for the gateway");
    everywhere.keywords = vec![secret.to_owned(), "gateway".to_owned()];
    everywhere.anchors = vec![anchor(secret, &format!("dir/{secret}"))];
    // The snippet around "needle" ends inside the value.
    let mut windowed = note("ws-1", "windowed");
    windowed.body = format!("{} needle {}{secret}{}", "p".repeat(200), "q".repeat(62), "r".repeat(200));
    // "resume" matches in the index and in no field as written: the snippet is the start.
    let mut started = note("ws-1", "started");
    started.summary = format!("résumé {}{secret}", "s".repeat(146));
    let mut pinned = note("ws-1", "pinned");
    (pinned.kind, pinned.summary, pinned.body) = (Some(Kind::Pinned), secret.to_owned(), format!("use {secret} here"));
    let mut retired = note("ws-1", "retired");
    retired.body = format!("retired {secret} gateway");
    let plain = note("ws-1", "plain gateway");
    let mut ids = Vec::new();
    for input in [everywhere, windowed, started, pinned, retired, plain] {
        ids.push(harness.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}")).id);
    }
    let gone = InvalidateInput {
        workspace_id: "ws-1".to_owned(),
        id: ids[4].clone(),
        expected_revision: 1,
        reason: format!("held {secret}"),
        superseded_by: String::new(),
        author: Author::User,
        provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
    };
    harness.memory.invalidate(gone).await.unwrap_or_else(|err| panic!("invalidate: {err}"));
    (harness, ids)
}

async fn run(memory: Memory, tool: ToolName, arguments: serde_json::Value) -> String {
    let session = AgentSession { id: "s1".to_owned(), role: "assistant".to_owned(), workspace_id: "ws-1".to_owned() };
    let tools = AgentTools::new(memory, Arc::new(OsRandom));
    tools.run(&session, tool, &arguments.to_string()).await.unwrap_or_else(|err| panic!("{tool:?}: {err}"))
}

fn unread(text: &str) {
    for piece in PIECES {
        assert!(!text.contains(piece), "{piece} reads in {text}");
    }
}

#[tokio::test]
async fn every_field_is_masked_before_it_is_cut_or_escaped() {
    let (harness, ids) = holding(SECRET).await;
    let masked = masking(&harness.memory, SECRET);
    let overview = run(masked.clone(), ToolName::Overview, json!({})).await;
    unread(&overview);
    assert!(overview.contains("[secret:vault]"), "{overview}");
    for id in &ids {
        let entry = run(masked.clone(), ToolName::Get, json!({ "id": id })).await;
        unread(&entry);
    }
    let entry = run(masked.clone(), ToolName::Get, json!({ "id": ids[0] })).await;
    assert_eq!(entry.matches("[secret:vault]").count(), 4, "label, root, path, summary: {entry}");
    for query in ["needle", "resume", "gateway", "windowed"] {
        let found = run(masked.clone(), ToolName::Search, json!({"query": query, "include_invalid": true})).await;
        assert!(found.starts_with("- "), "{query}: {found}");
        unread(&found);
    }
    // An entry is not found by a label that holds the value, which would tell that it was guessed.
    let label = format!("label {SECRET}");
    let refused = masked.get_by_label("ws-1", &label).await.map(|_| ()).unwrap_err();
    assert_eq!(refused.code(), Code::NotFound);
    assert_eq!(harness.memory.get_by_label("ws-1", &label).await.unwrap().id, ids[0]);
    assert_eq!(masked.get_by_label("ws-1", "windowed").await.unwrap().id, ids[1]);
}

/// Two workspaces that differ in the protected value alone answer every search alike: the results,
/// their order, their number and whether they are approximate say nothing of it.
#[tokio::test]
async fn a_search_answers_the_same_whatever_the_value_is() {
    let ((first, _), (second, _)) = (holding(SECRET).await, holding(OTHER).await);
    let mut queries: Vec<String> =
        ["gateway", "needle", "resume", "key", "secret vault", "label", "retired gateway", "nedle gatewai", "w=", "windowed plain"]
            .map(str::to_owned)
            .to_vec();
    for secret in [SECRET, OTHER] {
        let chars: Vec<char> = secret.chars().collect();
        queries.extend([3, 6].into_iter().flat_map(|width| chars.windows(width).map(String::from_iter)));
    }
    let mut told_apart = false;
    for query in &queries {
        for include_invalid in [false, true] {
            let asked = json!({"query": query, "include_invalid": include_invalid});
            let answers = [
                run(masking(&first.memory, SECRET), ToolName::Search, asked.clone()).await,
                run(masking(&second.memory, OTHER), ToolName::Search, asked.clone()).await,
            ];
            assert_eq!(answers[0], answers[1], "{query}");
            unread(&answers[0]);
            if !told_apart && query.starts_with("Zq8") {
                let bare = run(first.memory.clone(), ToolName::Search, asked.clone()).await;
                told_apart = bare != run(second.memory.clone(), ToolName::Search, asked).await;
            }
        }
    }
    assert!(told_apart, "without the mask these workspaces do not answer alike");
}
