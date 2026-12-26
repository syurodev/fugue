//! An import writes what was previewed or nothing.

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use fugue_platform::errcode::Code;

use super::rules::token;
use super::{note, Harness};
use crate::{ApplyInput, Choice, ImportClass, ListFilter, Preview, Previews, PREVIEW_CAP, PREVIEW_TTL};

fn input(workspace: &str, choices: Vec<Choice>) -> ApplyInput {
    ApplyInput { workspace_id: workspace.to_owned(), principal: "app".to_owned(), import_file: "notes.md".to_owned(), choices }
}

async fn labels(h: &Harness, workspace: &str) -> Vec<String> {
    let filter = ListFilter { workspace_id: workspace.to_owned(), ..ListFilter::default() };
    let mut labels: Vec<String> = h.memory.list(filter).await.unwrap_or_default().into_iter().map(|e| e.label).collect();
    labels.sort();
    labels
}

/// The export of two notes, from a workspace of another host.
async fn file() -> Vec<u8> {
    let source = Harness::new();
    for label in ["first", "second"] {
        source.memory.add(note("ws-1", label)).await.unwrap_or_else(|err| panic!("add: {err}"));
    }
    source.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"))
}

async fn preview(h: &Harness, workspace: &str, file: Vec<u8>) -> Preview {
    h.memory.preview(workspace, file).await.unwrap_or_else(|err| panic!("preview: {err}"))
}

fn kept(previews: &Previews, id: &str, workspace: &str, preview: Preview) {
    previews.keep(id.to_owned(), workspace.to_owned(), Arc::new(preview)).unwrap_or_else(|err| panic!("keep: {err}"));
}

#[tokio::test]
async fn a_workspace_that_changed_after_the_preview_gets_nothing() {
    let h = Harness::new();
    let previews = Previews::new(h.clock.clone());
    let shown = preview(&h, "ws-1", file().await).await;
    kept(&previews, "p1", "ws-1", shown);
    h.memory.add(note("ws-1", "meanwhile")).await.unwrap_or_else(|err| panic!("add: {err}"));
    let applied = previews.apply(&h.memory, "p1", input("ws-1", Vec::new())).await;
    assert_eq!(applied.err().map(|f| f.code()), Some(Code::MemoryImportStale));
    assert_eq!(labels(&h, "ws-1").await, ["meanwhile"]);
    // A stale preview is used up.
    let again = previews.apply(&h.memory, "p1", input("ws-1", Vec::new())).await;
    assert_eq!(again.err().map(|f| f.to_string()), Some("memory.import_stale: import preview not found or expired".to_owned()));
}

/// The database refuses the second entry of the file, inside the transaction that already holds
/// the first.
#[tokio::test]
async fn a_write_that_fails_half_way_leaves_nothing() {
    let h = Harness::new();
    let shown = preview(&h, "ws-1", file().await).await;
    h.store
        .call(|conn| {
            let trigger = "CREATE TRIGGER refuse BEFORE INSERT ON workspace_memory_entries WHEN NEW.label = 'second' \
                           BEGIN SELECT RAISE(ABORT, 'refused'); END";
            conn.execute_batch(trigger).map_err(|err| fugue_storage::db_error("plant", err))
        })
        .await
        .unwrap_or_else(|err| panic!("plant: {err}"));
    assert!(h.memory.apply(Arc::new(shown), input("ws-1", Vec::new())).await.is_err());
    assert!(labels(&h, "ws-1").await.is_empty());
    assert!(h.column("SELECT entry_id FROM workspace_memory_history").await.is_empty());
    assert!(h.events.0.lock().is_ok_and(|events| events.is_empty()));
}

#[tokio::test]
async fn a_dropped_call_applies_everything_and_uses_the_preview_up() {
    let h = Harness::new();
    let previews = Previews::new(h.clock.clone());
    let shown = preview(&h, "ws-1", file().await).await;
    kept(&previews, "p1", "ws-1", shown);
    {
        let mut call = Box::pin(previews.apply(&h.memory, "p1", input("ws-1", Vec::new())));
        let started = call.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        assert!(matches!(started, Poll::Pending));
    }
    let mut written = Vec::new();
    for _ in 0..1_000 {
        tokio::task::yield_now().await;
        written = labels(&h, "ws-1").await;
        if !written.is_empty() {
            break;
        }
    }
    assert_eq!(written, ["first", "second"]);
    let again = previews.apply(&h.memory, "p1", input("ws-1", Vec::new())).await;
    assert_eq!(again.err().map(|f| f.code()), Some(Code::MemoryImportStale));
}

#[tokio::test]
async fn a_preview_is_for_its_workspace_for_half_an_hour_and_among_eight() {
    let h = Harness::new();
    let previews = Previews::new(h.clock.clone());
    let shown = preview(&h, "ws-1", file().await).await;
    let stale = |applied: Result<_, crate::Failure>| applied.map(|_: crate::ApplyResult| ()).err().map(|f| f.code());
    kept(&previews, "p1", "ws-1", shown.clone());
    assert_eq!(stale(previews.apply(&h.memory, "p1", input("ws-2", Vec::new())).await), Some(Code::MemoryImportStale));
    h.clock.advance(PREVIEW_TTL);
    assert_eq!(stale(previews.apply(&h.memory, "p1", input("ws-1", Vec::new())).await), Some(Code::MemoryImportStale));
    for n in 0..=PREVIEW_CAP {
        kept(&previews, &format!("q{n}"), "ws-1", shown.clone());
    }
    assert_eq!(stale(previews.apply(&h.memory, "q0", input("ws-1", Vec::new())).await), Some(Code::MemoryImportStale));
    assert_eq!(stale(previews.apply(&h.memory, "q1", input("ws-1", Vec::new())).await), None);
}

/// The id is the key of the whole table: the Go host offers the entry and then fails to write it.
#[tokio::test]
async fn an_id_of_another_workspace_is_refused_at_the_preview() {
    let h = Harness::new();
    let mine = h.memory.add(note("ws-1", "mine")).await.unwrap_or_else(|err| panic!("add: {err}"));
    let exported = h.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"));
    let shown = preview(&h, "ws-2", exported).await;
    let item = &shown.items[0];
    assert_eq!((item.class, item.reject_reason.as_str()), (ImportClass::Rejected, "entry id is already used by another workspace"));
    assert!(item.local.is_none(), "nothing of {} is shown", mine.id);
}

#[tokio::test]
async fn an_entry_of_the_file_with_a_secret_is_not_shown_back() {
    let h = Harness::new();
    let secret = token();
    let text = String::from_utf8(file().await).unwrap_or_default();
    let planted = text.replacen("It is a note for the tests.", &secret, 1);
    let planted = planted.replacen("body_bytes: 27", &format!("body_bytes: {}", secret.len()), 1);
    assert_ne!(text, planted);
    let shown = preview(&h, "ws-1", planted.into_bytes()).await;
    let item = &shown.items[0];
    assert_eq!(item.class, ImportClass::Rejected);
    assert!(item.imported.is_none() && !item.reject_reason.contains(&secret));
    let applied = h.memory.apply(Arc::new(shown), input("ws-1", Vec::new())).await.unwrap_or_else(|err| panic!("apply: {err}"));
    assert_eq!((applied.added, applied.skipped), (1, 1));
}

#[tokio::test]
async fn a_file_name_with_a_secret_is_refused() {
    let h = Harness::new();
    let shown = preview(&h, "ws-1", file().await).await;
    let mut named = input("ws-1", Vec::new());
    named.import_file = format!("{}.md", token());
    let applied = h.memory.apply(Arc::new(shown), named).await;
    assert_eq!(applied.err().map(|f| f.code()), Some(Code::MemoryContainsSecret));
    assert!(labels(&h, "ws-1").await.is_empty());
}

#[tokio::test]
async fn an_oversized_file_and_one_of_endless_entries_are_refused() {
    let h = Harness::new();
    let head = "---\nformat: fugue-memory/1\nworkspace: w\nexported_at: \"2026-01-02T03:04:05Z\"\n---\n";
    let huge = vec![b'a'; crate::EXPORT_MAX_BYTES + 1];
    let block = "<!-- fugue:entry -->\n## l\n```yaml\nbody_bytes: 0\n```\n\n<!-- /fugue:entry -->\n";
    let many = format!("{head}{}", block.repeat(20_001)).into_bytes();
    for content in [huge, many] {
        let refused = h.memory.preview("ws-1", content).await;
        assert_eq!(refused.err().map(|f| f.code()), Some(Code::MemoryImportInvalid));
    }
}

/// YAML reads U+2028 and U+2029 as line breaks, so they are written escaped.
#[tokio::test]
async fn a_line_separator_survives_an_export() {
    let h = Harness::new();
    let mut input = note("ws-1", "separators");
    input.keywords = vec!["a\u{2028}b\u{2029}c".to_owned()];
    h.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}"));
    let exported = h.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"));
    assert!(String::from_utf8_lossy(&exported).contains("\"a\\Lb\\Pc\""));
    let shown = preview(&Harness::new(), "ws-1", exported).await;
    let keywords = shown.items[0].imported.as_ref().map(|e| e.keywords.clone());
    assert_eq!(keywords, Some(vec!["a\u{2028}b\u{2029}c".to_owned()]));
}
