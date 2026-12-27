//! What must be refused: secrets on every way in and out, text over its bounds, a query read as
//! syntax, an agent reaching past its workspace, and two writers of one revision.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_platform::ids::OsRandom;

use super::{anchor, note, Harness};
use crate::{
    AgentSession, AgentTools, Failure, InvalidateInput, Limits, ListFilter, Provenance, Scanner, SearchInput, ToolName, UpdateInput,
    Validity, VerifyInput,
};

/// A token shape the scanner knows. It is made here so that no file holds one.
pub(super) fn token() -> String {
    format!("ghp_{}", "a1B2".repeat(9))
}

fn refused<T>(result: Result<T, Failure>, code: Code) -> String {
    match result {
        Ok(_) => panic!("accepted, not refused with {code:?}"),
        Err(failure) => {
            assert_eq!(failure.code(), code, "{failure}");
            failure.to_string()
        }
    }
}

fn invalidate(workspace: &str, id: &str, reason: &str, superseded_by: &str) -> InvalidateInput {
    InvalidateInput {
        workspace_id: workspace.to_owned(),
        id: id.to_owned(),
        expected_revision: 1,
        reason: reason.to_owned(),
        superseded_by: superseded_by.to_owned(),
        author: crate::Author::User,
        provenance: Provenance::default(),
    }
}

async fn everything(h: &Harness, workspace: &str) -> Vec<crate::Entry> {
    let filter = ListFilter { workspace_id: workspace.to_owned(), ..ListFilter::default() };
    h.memory.list(filter).await.unwrap_or_else(|err| panic!("list: {err}"))
}

#[tokio::test]
async fn a_secret_is_refused_in_every_stored_field_and_never_repeated() {
    let h = Harness::new();
    let secret = token();
    let kept = h.memory.add(note("ws-1", "kept")).await.unwrap_or_else(|err| panic!("add: {err}"));
    let fields: [fn(&mut crate::AddInput, &str); 6] = [
        |input, s| input.label = s.to_owned(),
        |input, s| input.summary = s.to_owned(),
        |input, s| input.body = s.to_owned(),
        |input, s| input.keywords = vec![s.to_owned()],
        |input, s| input.anchors = vec![anchor(s, "a.txt")],
        |input, s| input.anchors = vec![anchor("main", s)],
    ];
    for (at, field) in fields.into_iter().enumerate() {
        let mut input = note("ws-1", &format!("new {at}"));
        field(&mut input, &secret);
        let added = refused(h.memory.add(input.clone()).await, Code::MemoryContainsSecret);
        let update = UpdateInput { id: kept.id.clone(), expected_revision: 1, content: input };
        let updated = refused(h.memory.update(update).await, Code::MemoryContainsSecret);
        assert!(!added.contains(&secret) && !updated.contains(&secret), "field {at}");
    }
    for (reason, successor) in [(secret.as_str(), ""), ("moved", secret.as_str())] {
        let message = refused(h.memory.invalidate(invalidate("ws-1", &kept.id, reason, successor)).await, Code::MemoryContainsSecret);
        assert!(!message.contains(&secret));
    }
    let entries = everything(&h, "ws-1").await;
    assert_eq!((entries.len(), entries[0].revision), (1, 1));
    assert!(h.events.0.lock().is_ok_and(|events| events.len() == 1));
}

#[tokio::test]
async fn an_export_refuses_a_stored_secret_wherever_it_is() {
    for column in ["label", "summary", "body", "invalid_reason", "superseded_by", "keywords_json", "anchors_json", "id"] {
        let h = Harness::new();
        h.memory.add(note("ws-1", "kept")).await.unwrap_or_else(|err| panic!("add: {err}"));
        // As an older host could have written it.
        let secret = token();
        let value = match column {
            "keywords_json" => format!("[\"{secret}\"]"),
            "anchors_json" => format!("[{{\"root_name\":\"main\",\"rel_path\":\"{secret}\",\"content_hash\":\"\"}}]"),
            _ => secret.clone(),
        };
        h.store
            .call(move |conn| {
                let sql = format!("UPDATE workspace_memory_entries SET {column} = ?1");
                conn.execute(&sql, [value]).map(drop).map_err(|err| fugue_storage::db_error("plant", err))
            })
            .await
            .unwrap_or_else(|err| panic!("plant: {err}"));
        let exported = h.memory.export("ws-1").await;
        assert!(exported.is_err(), "{column} was exported");
        let message = refused(exported, Code::MemoryContainsSecret);
        assert!(!message.contains(&secret), "{column}: {message}");
    }
}

#[tokio::test]
async fn unbounded_text_is_refused() {
    let h = Harness::new();
    let kept = h.memory.add(note("ws-1", "kept")).await.unwrap_or_else(|err| panic!("add: {err}"));
    let long = "a ".repeat(3_000);
    refused(h.memory.invalidate(invalidate("ws-1", &kept.id, &long, "")).await, Code::MemoryTooLarge);
    refused(h.memory.invalidate(invalidate("ws-1", &kept.id, "moved", &long)).await, Code::MemoryTooLarge);
    for anchors in [vec![anchor("main", "a"); 33], vec![anchor("main", &"p".repeat(4_097))], vec![anchor(&"r".repeat(257), "a")]] {
        let mut input = note("ws-1", "anchored");
        input.anchors = anchors;
        refused(h.memory.add(input).await, Code::MemoryTooLarge);
    }
    let input = SearchInput { workspace_id: "ws-1".to_owned(), query: "a".repeat(4_097), ..SearchInput::default() };
    refused(h.memory.search(input).await, Code::InvalidArgument);
}

/// Every pair of the characters FTS5, SQL and C strings give a meaning.
#[tokio::test]
async fn no_query_is_read_as_syntax() {
    let h = Harness::new();
    h.memory.add(note("ws-1", "kept")).await.unwrap_or_else(|err| panic!("add: {err}"));
    let parts = ["\"", "'", "*", "^", ":", "(", ")", "-", "+", "{", "}", "\0", "\\", "%", "NEAR", "AND", "OR", "NOT", "abc", " "];
    for first in parts {
        for second in parts {
            let query = format!("{first}{second}abc{second} {first}");
            let input = SearchInput { workspace_id: "ws-1".to_owned(), query, include_invalid: true, ..SearchInput::default() };
            if let Err(failure) = h.memory.search(input).await {
                panic!("{first:?} {second:?}: {failure}");
            }
        }
    }
}

fn session(id: &str, workspace: &str) -> AgentSession {
    AgentSession { id: id.to_owned(), role: "lead".to_owned(), workspace_id: workspace.to_owned() }
}

fn tools(h: &Harness) -> AgentTools {
    AgentTools::new(h.memory.clone(), Arc::new(OsRandom))
}

#[tokio::test]
async fn an_agent_reaches_only_the_memory_of_its_own_workspace() {
    let h = Harness::new();
    let mut input = note("ws-1", "theirs");
    input.summary = "The vault seals records.".to_owned();
    let theirs = h.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}"));
    let (tools, other) = (tools(&h), session("s-2", "ws-2"));
    let by_id = format!("{{\"id\":\"{}\"}}", theirs.id);
    refused(tools.run(&other, ToolName::Get, &by_id).await, Code::NotFound);
    refused(tools.run(&other, ToolName::Get, "{\"label\":\"theirs\"}").await, Code::NotFound);
    let found = tools.run(&other, ToolName::Search, "{\"query\":\"vault\",\"include_invalid\":true}").await;
    assert_eq!(found.ok().as_deref(), Some("No matching workspace memory entries found."));
    assert_eq!(tools.run(&other, ToolName::Overview, "{}").await.ok().as_deref(), Some("Workspace memory is empty."));
    assert!(!tools.instructions(&other).await.unwrap_or_default().contains("theirs"));
    let update = format!(
        "{{\"op\":\"update\",\"id\":\"{}\",\"revision\":1,\"kind\":\"note\",\"label\":\"mine\",\"summary\":\"Taken over.\"}}",
        theirs.id
    );
    refused(tools.run(&other, ToolName::Write, &update).await, Code::NotFound);
    let drop_it = format!("{{\"op\":\"invalidate\",\"id\":\"{}\",\"revision\":1,\"reason\":\"gone\"}}", theirs.id);
    refused(tools.run(&other, ToolName::Write, &drop_it).await, Code::NotFound);
    // No argument names a workspace, a session or an author.
    for name in ["workspace_id", "session_id", "author", "verified", "provenance"] {
        for (tool, rest) in [
            (ToolName::Overview, ""),
            (ToolName::Search, "\"query\":\"vault\","),
            (ToolName::Get, "\"label\":\"theirs\","),
            (ToolName::Write, "\"op\":\"add\",\"kind\":\"note\",\"label\":\"l\",\"summary\":\"s\","),
        ] {
            let arguments = format!("{{{rest}\"{name}\":\"ws-1\"}}");
            refused(tools.run(&other, tool, &arguments).await, Code::InvalidArgument);
            assert!(tool.plan(&arguments).is_err(), "{name} {}", tool.as_str());
        }
    }
    assert_eq!(everything(&h, "ws-1").await[0].revision, 1);
}

#[tokio::test]
async fn an_agent_writes_unverified_and_needs_a_session_in_a_workspace() {
    let h = Harness::new();
    let tools = tools(&h);
    let add = "{\"op\":\"add\",\"kind\":\"note\",\"label\":\"mine\",\"summary\":\"A note.\"}";
    for unbound in [session("s-1", ""), session("s-1", "  ")] {
        refused(tools.run(&unbound, ToolName::Write, add).await, Code::FailedPrecondition);
        refused(tools.run(&unbound, ToolName::Overview, "{}").await, Code::FailedPrecondition);
    }
    refused(tools.run(&session(" ", "ws-1"), ToolName::Write, add).await, Code::FailedPrecondition);
    let written = tools.run(&session("s-1", "ws-1"), ToolName::Write, add).await.unwrap_or_else(|err| panic!("write: {err}"));
    assert!(written.ends_with("revision=1 verified=false author=agent"), "{written}");
    let entry = everything(&h, "ws-1").await.remove(0);
    let provenance = (entry.provenance.principal.as_str(), entry.provenance.session_id.as_str(), entry.provenance.role.as_str());
    assert_eq!((entry.verified, provenance), (false, ("session", "s-1", "lead")));
}

#[tokio::test]
async fn a_session_is_rate_limited_and_a_workspace_is_bounded() {
    let limits = Limits { writes_per_session_hour: 2, valid_entries_per_workspace: 3, ..Limits::default() };
    let h = Harness::with(limits, Arc::new(Scanner));
    let tools = tools(&h);
    let add = |label: &str| format!("{{\"op\":\"add\",\"kind\":\"note\",\"label\":\"{label}\",\"summary\":\"A note.\"}}");
    let writer = session("s-1", "ws-1");
    for label in ["one", "two"] {
        tools.run(&writer, ToolName::Write, &add(label)).await.unwrap_or_else(|err| panic!("write: {err}"));
    }
    refused(tools.run(&writer, ToolName::Write, &add("three")).await, Code::MemoryRateLimited);
    h.clock.advance(std::time::Duration::from_secs(3_601));
    tools.run(&writer, ToolName::Write, &add("three")).await.unwrap_or_else(|err| panic!("after an hour: {err}"));
    refused(h.memory.add(note("ws-1", "four")).await, Code::MemoryLimitReached);
}

#[tokio::test]
async fn one_of_many_writers_of_a_revision_wins() {
    let h = Harness::new();
    let kept = h.memory.add(note("ws-1", "kept")).await.unwrap_or_else(|err| panic!("add: {err}"));
    let writers: Vec<_> = (0..8)
        .map(|n| {
            let memory = h.memory.clone();
            let mut content = note("ws-1", "kept");
            content.summary = format!("Writer {n}.");
            let update = UpdateInput { id: kept.id.clone(), expected_revision: 1, content };
            tokio::spawn(async move { memory.update(update).await })
        })
        .collect();
    let mut won = 0;
    for writer in writers {
        match writer.await.unwrap_or_else(|err| panic!("join: {err}")) {
            Ok(entry) => {
                won += 1;
                assert_eq!(entry.revision, 2);
            }
            Err(failure) => {
                assert_eq!((failure.code(), failure.current_revision), (Code::MemoryRevisionConflict, Some(2)));
            }
        }
    }
    let revisions = h.memory.history("ws-1", &kept.id).await.unwrap_or_default();
    assert_eq!((won, revisions.len()), (1, 2));
    let stale = VerifyInput { workspace_id: "ws-1".to_owned(), id: kept.id, expected_revision: 1, provenance: Provenance::default() };
    refused(h.memory.verify(stale).await, Code::MemoryRevisionConflict);
}

#[tokio::test]
async fn an_entry_of_another_workspace_is_not_there() {
    let h = Harness::new();
    let kept = h.memory.add(note("ws-1", "kept")).await.unwrap_or_else(|err| panic!("add: {err}"));
    refused(h.memory.get("ws-2", &kept.id).await, Code::NotFound);
    assert!(h.memory.history("ws-2", &kept.id).await.is_ok_and(|rows| rows.is_empty()));
    refused(h.memory.invalidate(invalidate("ws-2", &kept.id, "moved", "")).await, Code::NotFound);
    let verify =
        VerifyInput { workspace_id: "ws-2".to_owned(), id: kept.id.clone(), expected_revision: 1, provenance: Provenance::default() };
    refused(h.memory.verify(verify).await, Code::NotFound);
    assert_eq!(everything(&h, "ws-1").await[0].validity, Validity::Valid);
}

/// A listing is the last written first, whatever the validity, and what was written at one moment
/// in the order of the ids.
#[tokio::test]
async fn a_listing_is_the_last_written_first() {
    let h = Harness::new();
    let mut ids = Vec::new();
    for label in ["one", "two", "three"] {
        ids.push(h.memory.add(note("ws-1", label)).await.unwrap().id);
    }
    h.clock.advance(std::time::Duration::from_secs(1));
    h.memory.invalidate(invalidate("ws-1", &ids[1], "old", "")).await.unwrap();
    h.clock.advance(std::time::Duration::from_secs(1));
    h.memory.add(note("ws-1", "four")).await.unwrap();
    let labels: Vec<String> = everything(&h, "ws-1").await.into_iter().map(|entry| entry.label).collect();
    assert_eq!(labels, ["four", "two", "one", "three"]);
}
