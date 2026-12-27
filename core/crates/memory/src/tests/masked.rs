//! What a model reads when the vault protects a value: every field is masked before it is cut or
//! escaped, and a search answers as if the value had never been there.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_platform::ids::OsRandom;
use serde_json::json;

use super::{anchor, note, Harness};
use crate::{AgentSession, AgentTools, Author, InvalidateInput, Kind, Limits, Memory, Provenance, Scanner, SearchInput, ToolName};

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

/// The labels and scores a search finds, in order.
async fn ranked(memory: &Memory, query: &str) -> Vec<(String, f64)> {
    let input = SearchInput { workspace_id: "ws-1".to_owned(), query: query.to_owned(), include_invalid: true, ..SearchInput::default() };
    let found = memory.search(input).await.unwrap_or_else(|err| panic!("search {query}: {err}"));
    found.results.into_iter().map(|result| (result.label, result.score)).collect()
}

/// A note of `workspace` with this summary.
async fn saying(harness: &Harness, workspace: &str, label: &str, summary: &str) {
    let mut input = note(workspace, label);
    (input.summary, input.body) = (summary.to_owned(), "plain".to_owned());
    harness.clock.advance(std::time::Duration::from_secs(1));
    harness.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}"));
}

/// The order of what a session finds says nothing of another workspace. The host's index weighs a
/// word by how many entries of all workspaces hold it: writing it elsewhere and reading the order
/// here told what a third workspace holds.
#[tokio::test]
async fn the_order_a_session_gets_says_nothing_of_another_workspace() {
    let harness = Harness::new();
    saying(&harness, "ws-1", "second", "beta").await;
    saying(&harness, "ws-1", "first", "alpha").await;
    for n in 0..4 {
        saying(&harness, "ws-1", &format!("other {n}"), "unrelated").await;
    }
    let session = masking(&harness.memory, SECRET);
    let before = ranked(&session, "alpha beta").await;
    let host = ranked(&harness.memory, "alpha beta").await;
    assert_eq!([&before[0].0, &before[1].0], ["first", "second"]);
    for n in 0..20 {
        saying(&harness, "ws-2", &format!("theirs {n}"), "alpha").await;
    }
    assert_eq!(ranked(&session, "alpha beta").await, before);
    // The index of the host, which the app searches, does move with the other workspace.
    let moved = ranked(&harness.memory, "alpha beta").await;
    assert_eq!([&moved[0].0, &moved[1].0], ["second", "first"], "{host:?}");
}

const WORDS: [&str; 10] = ["gateway", "token", "vault", "session", "cache", "proxy", "route", "ledger", "worker", "branch"];

/// Words of [`WORDS`], the same for the same `seed`.
fn words(seed: &mut u64, count: u64) -> String {
    let mut next = || {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        *seed >> 33
    };
    let count = 1 + next() % count;
    (0..count).map(|_| WORDS[next() as usize % WORDS.len()]).collect::<Vec<_>>().join(" and the ")
}

fn written(seed: &mut u64, label: String) -> crate::AddInput {
    let mut input = note("ws-1", &label);
    (input.summary, input.body, input.keywords) =
        (format!("It is the {}.", words(seed, 3)), format!("This is the {}.", words(seed, 30)), vec![words(seed, 1)]);
    input
}

/// The ids and scores of the valid entries found, in order.
async fn scored(memory: &Memory, query: &str) -> Vec<(String, f64)> {
    let input = SearchInput { workspace_id: "ws-1".to_owned(), query: query.to_owned(), limit: 30, ..SearchInput::default() };
    let found = memory.search(input).await.unwrap_or_else(|err| panic!("search {query}: {err}"));
    found.results.into_iter().map(|result| (result.id, result.score)).collect()
}

/// A kept index is brought up to date where the entries changed, and then ranks as one made anew:
/// the weights of its words are those of what it holds now.
#[tokio::test]
async fn an_updated_index_ranks_as_a_new_one() {
    let harness = Harness::new();
    let mut seed = 7;
    let mut entries = Vec::new();
    for n in 0..60 {
        entries.push(harness.memory.add(written(&mut seed, format!("entry {n}"))).await.unwrap());
    }
    let kept = masking(&harness.memory, SECRET);
    let queries = ["gateway", "token vault", "session cache proxy", "route ledger worker branch", "gatew", "toke vaul", "entry 7"];
    for round in 0..14 {
        let changed = &entries[round * 2];
        let content = written(&mut seed, changed.label.clone());
        let update = crate::UpdateInput { id: changed.id.clone(), expected_revision: changed.revision, content };
        harness.memory.update(update).await.unwrap();
        let gone = InvalidateInput {
            workspace_id: "ws-1".to_owned(),
            id: entries[round * 2 + 1].id.clone(),
            expected_revision: 1,
            reason: "old".to_owned(),
            superseded_by: String::new(),
            author: Author::User,
            provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
        };
        harness.memory.invalidate(gone).await.unwrap();
        harness.memory.add(written(&mut seed, format!("late {round}"))).await.unwrap();
        // A sibling has indexes of its own: this one is made now.
        let new = masking(&harness.sibling(Limits::default(), Arc::new(Scanner)), SECRET);
        for query in queries {
            let (updated, made) = (scored(&kept, query).await, scored(&new, query).await);
            assert_eq!(updated, made, "round {round}: {query}");
            assert!(!made.is_empty(), "{query}");
        }
    }
    // It was never made anew: the first search of a round after the first took out two entries.
    assert_eq!(kept.masked_indexes().taken_out("ws-1"), 2 * 13);
}

/// The kept index is of the entries as they were: a write, or another value, is seen at once.
#[tokio::test]
async fn a_kept_index_follows_the_entries_and_the_mask() {
    let (harness, _) = holding(SECRET).await;
    let value = Arc::new(AtomicBool::new(true));
    let seen = Arc::clone(&value);
    let memory = harness.memory.masking_with(Arc::new(move |text: &str| match seen.load(Ordering::SeqCst) {
        true => text.replace(SECRET, "[secret:vault]"),
        false => text.replace(SECRET, "[secret:vault]").replace("gateway", "[secret:vault]"),
    }));
    let before = ranked(&memory, "gateway").await.len();
    assert!(before > 0);
    assert_eq!(ranked(&memory, "gateway").await.len(), before);
    harness.memory.add(note("ws-1", "gateway added")).await.unwrap();
    assert_eq!(ranked(&memory, "gateway").await.len(), before + 1);
    assert_eq!(memory.masked_indexes().count(), 1);
    // "gateway" is protected from now on.
    value.store(false, Ordering::SeqCst);
    assert!(ranked(&memory, "gateway").await.is_empty());
    memory.masked_indexes().forget();
    assert_eq!(memory.masked_indexes().count(), 0);
}

/// An entry that holds the value and is written while a search runs: its match says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_during_a_search_is_not_searched_as_stored() {
    let harness = Harness::new();
    harness.memory.add(note("ws-1", "plain gateway")).await.unwrap();
    let (writer, wrote) = (harness.memory.clone(), Arc::new(AtomicBool::new(false)));
    let handle = tokio::runtime::Handle::current();
    // The mask runs after the entries were read and before the index is asked.
    let memory = harness.memory.masking_with(Arc::new(move |text: &str| {
        if !wrote.swap(true, Ordering::SeqCst) {
            let mut late = note("ws-1", "late gateway");
            late.summary = format!("gateway key {SECRET}");
            handle.block_on(writer.add(late)).unwrap();
        }
        text.replace(SECRET, "[secret:vault]")
    }));
    let found: Vec<String> = ranked(&memory, "gateway").await.into_iter().map(|(label, _)| label).collect();
    assert_eq!(found, ["plain gateway"]);
}

/// Of the entries no longer valid, a masked search looks at so many, the last written ones.
#[tokio::test]
async fn a_masked_search_looks_at_a_bounded_number_of_old_entries() {
    let harness = Harness::new();
    for n in 0..3 {
        let entry = harness.memory.add(note("ws-1", &format!("retired {n}"))).await.unwrap();
        harness.clock.advance(std::time::Duration::from_secs(1));
        let gone = InvalidateInput {
            workspace_id: "ws-1".to_owned(),
            id: entry.id,
            expected_revision: 1,
            reason: "old".to_owned(),
            superseded_by: String::new(),
            author: Author::User,
            provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
        };
        harness.memory.invalidate(gone).await.unwrap();
    }
    let two = Limits { old_entries_searched: 2, ..Limits::default() };
    let bounded = harness.sibling(two, Arc::new(Scanner));
    let labels = |found: Vec<(String, f64)>| found.into_iter().map(|(label, _)| label).collect::<Vec<_>>();
    let session = masking(&bounded, SECRET);
    assert_eq!(labels(ranked(&session, "retired").await), ["retired 2", "retired 1"]);
    // The unmasked search of the app looks at all of them.
    assert_eq!(ranked(&bounded, "retired").await.len(), 3);
    // A session is told that not all were looked at, whether something was found or not.
    let line = "Only the 2 last written entries that are no longer valid were searched.";
    for query in ["retired", "nothing"] {
        let found = run(session.clone(), ToolName::Search, json!({"query": query, "include_invalid": true})).await;
        assert!(found.ends_with(&format!("\n{line}")), "{query}: {found}");
        let found = run(session.clone(), ToolName::Search, json!({ "query": query })).await;
        assert!(!found.contains(line), "{query}: {found}");
    }
    let all = harness.sibling(Limits { old_entries_searched: 3, ..Limits::default() }, Arc::new(Scanner));
    let found = run(masking(&all, SECRET), ToolName::Search, json!({"query": "retired", "include_invalid": true})).await;
    assert!(!found.contains("Only the"), "{found}");
}

/// That an entry is looked for by a protected label takes what any lookup takes: it is asked of
/// the database like the others.
#[tokio::test]
async fn a_protected_label_is_looked_up_like_any_other() {
    let harness = Harness::new();
    let masked = masking(&harness.memory, SECRET);
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let (entered, held) = tokio::sync::oneshot::channel();
    let store = Arc::clone(&harness.store);
    let holding = tokio::spawn(async move {
        let wait = move |_: &mut fugue_storage::rusqlite::Connection| {
            let _ = entered.send(());
            let _ = blocked.recv();
            Ok(())
        };
        store.call(wait).await
    });
    held.await.unwrap();
    let mut lookup = Box::pin(masked.get_by_label("ws-1", SECRET));
    tokio::select! {
        biased;
        _ = lookup.as_mut() => panic!("answered without the database"),
        () = std::future::ready(()) => {}
    }
    release.send(()).unwrap();
    assert_eq!(lookup.await.map(|_| ()).unwrap_err().code(), Code::NotFound);
    holding.await.unwrap().unwrap();
}
