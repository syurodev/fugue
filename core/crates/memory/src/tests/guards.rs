//! One test for each check that another test would not miss.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use fugue_platform::errcode::Code;

use super::rules::token;
use super::{anchor, note, Harness};
use crate::{
    AddInput, ApplyInput, Choice, ImportChoice, ImportClass, Limits, ListFilter, Memory, Preview, Previews, RestoreInput, Scanner,
    SearchInput, SecretScanner, Time, UpdateInput, PREVIEW_CAP,
};

/// A scanner that finds nothing, to plant what the real one would refuse.
struct Blind;

impl SecretScanner for Blind {
    fn kinds(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}

/// The real scanner, counting what it is asked.
#[derive(Default)]
struct Counting(AtomicU64);

impl SecretScanner for Counting {
    fn kinds(&self, text: &str) -> Vec<String> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Scanner.kinds(text)
    }
}

async fn add(memory: &Memory, input: AddInput) -> String {
    memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}")).id
}

fn update(id: &str, content: AddInput) -> UpdateInput {
    UpdateInput { id: id.to_owned(), expected_revision: 1, content }
}

async fn exported(h: &Harness) -> String {
    let file = h.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"));
    String::from_utf8(file).unwrap_or_default()
}

async fn preview(h: &Harness, file: String) -> Preview {
    h.memory.preview("ws-1", file.into_bytes()).await.unwrap_or_else(|err| panic!("preview: {err}"))
}

fn input(choices: Vec<Choice>) -> ApplyInput {
    ApplyInput { workspace_id: "ws-1".to_owned(), principal: "app".to_owned(), import_file: "notes.md".to_owned(), choices }
}

async fn labels(h: &Harness) -> Vec<String> {
    let filter = ListFilter { workspace_id: "ws-1".to_owned(), ..ListFilter::default() };
    let mut labels: Vec<String> = h.memory.list(filter).await.unwrap_or_default().into_iter().map(|e| e.label).collect();
    labels.sort();
    labels
}

/// The revision to bring back passes the checks of a new write, whatever wrote it.
#[tokio::test]
async fn a_restore_checks_the_revision_it_brings_back() {
    let h = Harness::new();
    let blind = h.sibling(Limits::default(), Arc::new(Blind));
    let mut planted = note("ws-1", "planted");
    planted.body = token();
    let id = add(&blind, planted).await;
    h.memory.update(update(&id, note("ws-1", "planted"))).await.unwrap_or_else(|err| panic!("update: {err}"));
    let restore = || RestoreInput {
        workspace_id: "ws-1".to_owned(),
        id: id.clone(),
        restore_revision: 1,
        expected_revision: 2,
        provenance: crate::Provenance::default(),
    };
    assert_eq!(h.memory.restore(restore()).await.err().map(|f| f.code()), Some(Code::MemoryContainsSecret));
    // And the sizes: a summary no write would take today.
    h.store
        .call(|conn| {
            let long = "UPDATE workspace_memory_history SET body = 'A body.', summary = printf('%.*c', 201, 'a') WHERE revision = 1";
            conn.execute_batch(long).map_err(|err| fugue_storage::db_error("plant", err))
        })
        .await
        .unwrap_or_else(|err| panic!("plant: {err}"));
    assert_eq!(h.memory.restore(restore()).await.err().map(|f| f.code()), Some(Code::MemoryTooLarge));
}

/// The counts come first: nothing of a write with too many is scanned.
#[tokio::test]
async fn too_many_keywords_are_refused_before_any_is_scanned() {
    let scanner = Arc::new(Counting::default());
    let h = Harness::with(Limits::default(), scanner.clone());
    let mut many = note("ws-1", "many");
    many.keywords = vec!["word".to_owned(); 1_000];
    assert_eq!(h.memory.add(many).await.err().map(|f| f.code()), Some(Code::MemoryTooLarge));
    let mut anchored = note("ws-1", "anchored");
    anchored.anchors = (0..33).map(|_| anchor("repo", "a.txt")).collect();
    assert_eq!(h.memory.add(anchored).await.err().map(|f| f.code()), Some(Code::MemoryTooLarge));
    assert_eq!(scanner.0.load(Ordering::Relaxed), 0);
}

/// The id of a file is shown back, so it is scanned, and it is short and one word.
#[tokio::test]
async fn an_id_of_a_file_is_checked() {
    let h = Harness::new();
    let id = add(&h.memory, note("ws-1", "first")).await;
    let file = exported(&h).await;
    let line = format!("id: {id}\n");
    assert!(file.contains(&line), "{file}");
    let with = |id: &str| file.replace(&line, &format!("id: \"{id}\"\n"));

    let secret = token();
    let shown = preview(&h, with(&secret)).await;
    let item = &shown.items[0];
    assert_eq!((item.class, item.entry_id.as_str()), (ImportClass::Rejected, ""));
    assert!(item.reject_reason.contains("secret") && !item.reject_reason.contains(&secret), "{}", item.reject_reason);

    for bad in ["x".repeat(257), "a\\x01b".to_owned(), "a b".to_owned()] {
        let shown = preview(&h, with(&bad)).await;
        assert_eq!(shown.items[0].reject_reason, "entry id is not valid", "{bad:?}");
    }
    assert_eq!(preview(&h, with(&"x".repeat(256))).await.items[0].class, ImportClass::LabelConflict);
}

#[tokio::test]
async fn an_entry_with_other_anchors_is_not_the_same() {
    let h = Harness::new();
    h.file("repo", "a.txt", "alpha");
    let mut anchored = note("ws-1", "anchored");
    anchored.anchors = vec![anchor("repo", "a.txt")];
    add(&h.memory, anchored).await;
    let file = exported(&h).await;
    assert_eq!(preview(&h, file.clone()).await.items[0].class, ImportClass::Skip);
    assert!(file.contains("a.txt"), "{file}");
    assert_eq!(preview(&h, file.replace("a.txt", "b.txt")).await.items[0].class, ImportClass::Conflict);
}

/// A label conflict is not counted at the preview, so the apply counts the entry a rename adds.
#[tokio::test]
async fn an_import_does_not_pass_the_capacity() {
    let h = Harness::new();
    let source = Harness::new();
    add(&source.memory, note("ws-1", "held")).await;
    let file = exported(&source).await.replace("id: mem-1\n", "id: other-1\n");
    add(&h.memory, note("ws-1", "held")).await;
    let full = h.sibling(Limits { valid_entries_per_workspace: 1, ..Limits::default() }, Arc::new(Scanner));
    let shown = full.preview("ws-1", file.into_bytes()).await.unwrap_or_else(|err| panic!("preview: {err}"));
    assert_eq!(shown.items[0].class, ImportClass::LabelConflict);
    let rename = Choice { item_id: "item-1".to_owned(), choice: Some(ImportChoice::Rename), new_label: "held too".to_owned() };
    let applied = full.apply(Arc::new(shown), input(vec![rename])).await;
    assert_eq!(applied.err().map(|f| f.code()), Some(Code::MemoryLimitReached));
    assert_eq!(labels(&h).await, ["held"]);
}

/// A raw line separator is refused, and the reason names it.
#[tokio::test]
async fn a_raw_line_separator_is_refused_by_name() {
    let h = Harness::new();
    add(&h.memory, note("ws-1", "first")).await;
    let file = exported(&h).await;
    for raw in ['\u{85}', '\u{2028}', '\u{2029}'] {
        let planted = file.replace("The host checks", &format!("The host{raw}checks"));
        assert_ne!(planted, file);
        let shown = preview(&h, planted).await;
        assert_eq!(shown.items[0].reject_reason, "entry yaml metadata holds a raw U+0085, U+2028 or U+2029 line separator");
    }
    let planted = file.replace("Workspace: one", "Workspace\u{2028}one");
    let refused = h.memory.preview("ws-1", planted.into_bytes()).await;
    let message = refused.err().map(|f| f.to_string()).unwrap_or_default();
    assert!(message.contains("U+2028"), "{message}");
}

/// The words an entry no longer has no longer find it.
#[tokio::test]
async fn an_update_takes_the_old_words_out_of_the_index() {
    let h = Harness::new();
    let mut before = note("ws-1", "fruit");
    before.summary = "The persimmon is kept.".to_owned();
    let id = add(&h.memory, before).await;
    let mut after = note("ws-1", "fruit");
    after.summary = "The quince is kept.".to_owned();
    h.memory.update(update(&id, after)).await.unwrap_or_else(|err| panic!("update: {err}"));
    let found = |query: &str| {
        let input = SearchInput { workspace_id: "ws-1".to_owned(), query: query.to_owned(), ..SearchInput::default() };
        let memory = h.memory.clone();
        async move { memory.search(input).await.map(|found| found.results.len()).unwrap_or_default() }
    };
    assert_eq!((found("persimmon").await, found("quince").await), (0, 1));
}

/// While one call applies a preview, no other call can, and it is not dropped for newer ones: a
/// refused apply finds it again.
#[tokio::test]
async fn a_preview_being_applied_is_left_to_its_call() {
    let h = Harness::new();
    let source = Harness::new();
    add(&source.memory, note("ws-1", "from a file")).await;
    let shown = Arc::new(preview(&h, exported(&source).await).await);
    let previews = Previews::default();
    let now = Time::from_system(h.clock_now());
    let keep = |id: String| previews.keep(id, "ws-1".to_owned(), shown.clone(), now).unwrap_or_else(|err| panic!("keep: {err}"));
    keep("first".to_owned());

    let unknown = Choice { item_id: "item-9".to_owned(), choice: None, new_label: String::new() };
    let mut running = Box::pin(previews.apply(&h.memory, "first", input(vec![unknown])));
    let mut context = Context::from_waker(Waker::noop());
    assert!(running.as_mut().poll(&mut context).is_pending());
    // Its task has not run yet: the second call is refused at once, not queued behind it.
    let mut second = Box::pin(previews.apply(&h.memory, "first", input(Vec::new())));
    let second = second.as_mut().poll(&mut context);
    assert!(matches!(&second, Poll::Ready(Err(failure)) if failure.code() == Code::MemoryImportStale));
    for n in 0..PREVIEW_CAP {
        keep(format!("newer {n}"));
    }
    assert_eq!(running.await.err().map(|f| f.code()), Some(Code::InvalidArgument));
    let again = previews.apply(&h.memory, "first", input(Vec::new())).await;
    assert_eq!(again.map(|applied| applied.added).map_err(|f| f.code()), Ok(1));
}

/// The headings, the workspace name and the refusal of an export show nothing of a secret, however
/// long the text around it, and stay short.
#[tokio::test]
async fn text_of_a_file_or_a_name_is_scanned_whole_and_bounded() {
    let h = Harness::new();
    let secret = token();
    // The secret starts before the cut of 1024 bytes and ends after it.
    let heading = format!("{} {secret}", "h".repeat(1_000));
    let head = "---\nformat: fugue-memory/1\nworkspace: w\nexported_at: 2026-01-02T03:04:05Z\n---\n";
    let broken = format!("{head}<!-- fugue:entry -->\n## {heading}\n<!-- /fugue:entry -->\n");
    let shown = preview(&h, broken.clone()).await;
    assert_eq!((shown.items[0].class, shown.items[0].label.as_str()), (ImportClass::Rejected, ""));
    let long = preview(&h, broken.replace(&secret, "none")).await;
    assert_eq!(long.items[0].label.len(), 1_005);
    let long = preview(&h, broken.replace(&secret, &"n".repeat(5_000))).await;
    assert_eq!(long.items[0].label.len(), 1_024);
    let named = broken.replace("workspace: w\n", &format!("workspace: {secret}\n"));
    assert_eq!(preview(&h, named).await.workspace_name, "");

    let refused = h.memory.export(&secret).await;
    let message = refused.err().map(|f| f.to_string()).unwrap_or_default();
    assert!(message.contains("workspace name") && !message.contains(&secret), "{message}");

    let blind = h.sibling(Limits::default(), Arc::new(Blind));
    for n in 0..25 {
        let mut planted = note("ws-1", &format!("planted {n}"));
        planted.body = secret.clone();
        add(&blind, planted).await;
    }
    h.store
        .call(|conn| {
            let long = "UPDATE workspace_memory_entries SET label = printf('%.*c', 100000, 'a') || label";
            conn.execute_batch(long).map_err(|err| fugue_storage::db_error("plant", err))
        })
        .await
        .unwrap_or_else(|err| panic!("plant: {err}"));
    let message = h.memory.export("ws-1").await.err().map(|f| f.to_string()).unwrap_or_default();
    assert!(message.ends_with("; and 5 more") && !message.contains(&secret), "{message}");
    assert!(message.len() < 20 * 400, "{} bytes", message.len());
}
