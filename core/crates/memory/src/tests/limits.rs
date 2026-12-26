//! What one query and one import file can make the host do and keep is bounded.

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Waker};
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{note, Harness};
use crate::{ImportClass, Limits, Memory, Preview, Previews, Scanner, SearchInput, PREVIEW_CAP, PREVIEW_TTL};

/// The results, and whether they come from the fallback, which is what a query gets when some term
/// it was matched by is in no entry.
async fn search(memory: &Memory, query: &str) -> Result<(Vec<(String, f64)>, bool), Code> {
    let input = SearchInput { workspace_id: "ws-1".to_owned(), query: query.to_owned(), include_invalid: true, ..SearchInput::default() };
    let found = memory.search(input).await.map_err(|failure| failure.code())?;
    Ok((found.results.into_iter().map(|result| (result.label, result.score)).collect(), found.approximate))
}

async fn with_notes(count: usize) -> Harness {
    let h = Harness::new();
    for n in 0..count {
        h.memory.add(note("ws-1", &format!("note {n}"))).await.unwrap_or_else(|err| panic!("add: {err}"));
    }
    h
}

/// A word asked for again, in any case, is the same term: it neither scores again nor takes one of
/// the sixteen places.
#[tokio::test]
async fn a_repeated_word_is_one_term() {
    let h = with_notes(2).await;
    let once = search(&h.memory, "request").await;
    assert_eq!(once.as_ref().map(|(found, approximate)| (found.len(), *approximate)), Ok((2, false)));
    assert_eq!(search(&h.memory, "request Request REQUEST").await, once);
    let again = "request ".repeat(200);
    assert_eq!(search(&h.memory, &format!("{again}absent")).await.map(|(_, approximate)| approximate), Ok(true));
}

/// The entry is found by the words that count; a word past the sixteenth is not looked for.
#[tokio::test]
async fn only_the_first_sixteen_terms_are_matched() {
    let h = Harness::new();
    let words = [
        "anchor", "branch", "cursor", "daemon", "engine", "filter", "gateway", "handler", "index", "journal", "kernel", "lease", "marker",
        "notice", "outbox", "parser",
    ];
    let mut input = note("ws-1", "sixteen");
    input.body = format!("The host has the {}.", words.join(" and the "));
    h.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}"));
    let mut old = note("ws-1", "old sixteen");
    old.body = format!("The host has the {}.", words.join(" and the "));
    let old = h.memory.add(old).await.unwrap_or_else(|err| panic!("add: {err}"));
    let reason = crate::InvalidateInput {
        workspace_id: "ws-1".to_owned(),
        id: old.id,
        expected_revision: 1,
        reason: "It was replaced.".to_owned(),
        superseded_by: String::new(),
        author: crate::Author::User,
        provenance: crate::Provenance::default(),
    };
    h.memory.invalidate(reason).await.unwrap_or_else(|err| panic!("invalidate: {err}"));
    let found = |query: String| {
        let memory = h.memory.clone();
        async move { search(&memory, &query).await.map(|(results, approximate)| (results.len(), approximate)) }
    };
    let all = words.join(" ");
    // The seventeenth word is not looked for; as the first it is, and no entry has it.
    assert_eq!(found(format!("{all} zebra")).await, Ok((2, false)));
    assert_eq!(found(format!("zebra {all}")).await.map(|(_, approximate)| approximate), Ok(true));
}

/// A limit of nothing has passed at the first look SQLite takes, whatever the machine.
#[tokio::test]
async fn a_search_past_its_time_is_stopped_and_stops_nothing_else() {
    let h = with_notes(30).await;
    let none = Limits { search_time: Duration::ZERO, ..Limits::default() };
    let hurried = h.sibling(none, Arc::new(Scanner));
    assert_eq!(search(&hurried, "request").await, Err(Code::DeadlineExceeded));
    // Another caller's statement on the same connection, of many steps: nothing watches it.
    let counted = h
        .column("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100000) SELECT CAST(COUNT(*) AS TEXT) FROM n")
        .await;
    assert_eq!(counted, ["100000"]);
    assert_eq!(search(&h.memory, "request").await.map(|(found, _)| found.len()), Ok(10));
}

/// A file with `count` entries, each with `list` as the lines after its metadata's `label`.
fn file_with(count: usize, extra: &str) -> Vec<u8> {
    let mut file = "---\nformat: fugue-memory/1\nworkspace: w\nexported_at: 2026-01-02T03:04:05Z\n---\n".to_owned();
    for n in 0..count {
        file.push_str(&format!(
            "\n<!-- fugue:entry -->\n## entry {n}\n\n```yaml\nid: e{n}\nkind: note\nlabel: entry {n}\nsummary: A note.\n{extra}\
             author: user\nverified: true\nvalidity: valid\nupdated_at: 2026-01-02T03:04:05Z\nbody_bytes: 0\n```\n\n<!-- /fugue:entry -->\n"
        ));
    }
    file.into_bytes()
}

async fn preview(memory: &Memory, file: Vec<u8>) -> Preview {
    memory.preview("ws-1", file).await.unwrap_or_else(|err| panic!("preview: {err}"))
}

/// The list stops at its first item too many, while it is read: the entry is never decoded, so it
/// has no id.
#[tokio::test]
async fn a_long_list_of_a_file_is_refused_and_not_kept() {
    let h = Harness::new();
    let keywords = format!("keywords: [{}]\n", vec!["k"; 100_000].join(","));
    let anchors = format!("anchors: [{}]\n", vec!["{root: r, path: p}"; 33].join(","));
    for (extra, reason) in [(keywords, "memory keywords exceed 20 entries"), (anchors, "memory anchors exceed 32 entries")] {
        let shown = preview(&h.memory, file_with(3, &extra)).await;
        for item in &shown.items {
            assert_eq!((item.class, item.entry_id.as_str(), item.reject_reason.as_str()), (ImportClass::Rejected, "", reason));
        }
        assert_eq!(shown.items.len(), 3);
        assert!(shown.bytes() < 4 * 1024, "kept {} bytes", shown.bytes());
    }
}

/// An entry that is read and then refused is named, and nothing else of it is kept.
#[tokio::test]
async fn a_rejected_entry_is_not_kept() {
    let h = Harness::new();
    let file = file_with(1, &format!("keywords: [\"{}\"]\n", "k".repeat(100_000)));
    let shown = preview(&h.memory, file).await;
    let item = &shown.items[0];
    assert_eq!((item.class, item.entry_id.as_str()), (ImportClass::Rejected, "e0"));
    assert!(item.imported.is_none() && item.local.is_none());
    assert!(shown.bytes() < 4 * 1024, "kept {} bytes", shown.bytes());
}

#[tokio::test]
async fn the_previews_kept_are_bounded_by_their_bytes() {
    let h = Harness::new();
    let keywords = format!("keywords: [{}]\n", vec!["a keyword of thirty characters"; 20].join(","));
    let shown = Arc::new(preview(&h.memory, file_with(4, &keywords)).await);
    let one = shown.bytes();
    assert!(one > 4 * 20 * 30, "{one} bytes");
    let previews = Previews::holding(h.clock.clone(), 2 * one);
    for n in 0..PREVIEW_CAP {
        let kept = previews.keep(format!("p{n}"), "ws-1".to_owned(), shown.clone());
        kept.unwrap_or_else(|err| panic!("keep: {err}"));
        assert!(previews.bytes() <= 2 * one);
    }
    assert_eq!(previews.bytes(), 2 * one);
    // One that never fits is refused and costs the others nothing.
    let small = Previews::holding(h.clock.clone(), one - 1);
    let refused = small.keep("big".to_owned(), "ws-1".to_owned(), shown);
    assert_eq!(refused.err().map(|f| f.code()), Some(Code::MemoryImportInvalid));
    assert_eq!(small.bytes(), 0);
}

/// Every item that meets a label holds its own copy of the entry that has it, so a preview is
/// bounded while it is built.
#[tokio::test]
async fn a_preview_that_grows_too_large_is_refused() {
    let h = Harness::new();
    let mut held = note("ws-1", "held");
    held.body = "A long line of the note. ".repeat(300);
    h.memory.add(held).await.unwrap_or_else(|err| panic!("add: {err}"));
    let file = String::from_utf8(file_with(20, "")).unwrap_or_default();
    let mut same = file.clone();
    for n in 0..20 {
        same = same.replace(&format!("label: entry {n}\n"), "label: held\n");
    }
    assert_eq!(preview(&h.memory, same.clone().into_bytes()).await.items.len(), 20);
    let small = h.sibling(Limits { preview_bytes: 64 * 1024, ..Limits::default() }, Arc::new(Scanner));
    assert_eq!(preview(&small, file.into_bytes()).await.items.len(), 20);
    let refused = small.preview("ws-1", same.into_bytes()).await;
    assert_eq!(refused.err().map(|f| f.code()), Some(Code::MemoryImportInvalid));
}

/// The timer is there while a preview waits, and only then. The clock of the host and the
/// runtime's are moved together.
#[tokio::test(start_paused = true)]
async fn an_expired_preview_is_freed_without_a_call() {
    let h = Harness::new();
    let shown = Arc::new(preview(&h.memory, file_with(1, "")).await);
    let one = shown.bytes();
    let previews = Previews::new(h.clock.clone());
    let pass = |time: Duration| {
        h.clock.advance(time);
        // The sleep lets the timer that came due run.
        tokio::time::sleep(time + Duration::from_millis(1))
    };
    let keep = |id: &str| previews.keep(id.to_owned(), "ws-1".to_owned(), shown.clone()).unwrap_or_else(|err| panic!("keep: {err}"));
    assert!(!previews.waits_for_an_expiry());
    keep("first");
    let later = Duration::from_secs(600);
    pass(later).await;
    keep("second");
    assert_eq!(previews.bytes(), 2 * one);
    pass(PREVIEW_TTL - later).await;
    assert_eq!((previews.bytes(), previews.waits_for_an_expiry()), (one, true));
    pass(later).await;
    assert_eq!((previews.bytes(), previews.waits_for_an_expiry()), (0, false));
}

/// While one preview is built another is refused, also when the caller of the first is gone.
#[tokio::test]
async fn one_preview_is_built_at_a_time() {
    let h = Harness::new();
    let previews = Previews::new(h.clock.clone());
    let build = |id: &str| {
        let answer = |shown: &Preview| shown.items.len();
        previews.preview(&h.memory, id.to_owned(), "ws-1".to_owned(), file_with(1, ""), answer)
    };
    let mut context = Context::from_waker(Waker::noop());
    let mut first = Box::pin(build("first"));
    assert!(first.as_mut().poll(&mut context).is_pending());
    assert_eq!(build("second").await.err().map(|f| f.code()), Some(Code::MemoryRateLimited));
    drop(first);
    assert_eq!(build("third").await.err().map(|f| f.code()), Some(Code::MemoryRateLimited));
    // Its task goes on, ends, and frees the place.
    while previews.bytes() == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(build("fourth").await.ok(), Some(1));
}
