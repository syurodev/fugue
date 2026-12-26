//! An apply needs its workspace.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Sequence;

use super::{anchor, note, FakeWorkspaces, Harness};
use crate::{ApplyInput, Limits, Memory, Opening, Parts, Previews, Scanner, Workspaces};

/// The workspaces of the harness, which can be closed for a while.
struct Closing {
    open: FakeWorkspaces,
    closed: AtomicBool,
}

impl Workspaces for Closing {
    fn open<'a>(&'a self, workspace_id: &'a str) -> Opening<'a> {
        if self.closed.load(Ordering::SeqCst) {
            let refused = Error::new(Code::DeadlineExceeded, "the files of the workspace did not answer in time");
            return Box::pin(std::future::ready(Err(refused)));
        }
        self.open.open(workspace_id)
    }
}

#[tokio::test]
async fn an_apply_without_its_workspace_writes_nothing_and_keeps_the_preview() {
    let source = Harness::new();
    source.file("repo", "a.go", "package a");
    source.file("repo", "gone.go", "package gone");
    let mut input = note("ws-1", "anchored");
    input.anchors = vec![anchor("repo", "a.go"), anchor("repo", "gone.go")];
    source.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}"));
    let file = source.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"));

    let h = Harness::new();
    h.file("repo", "a.go", "package a");
    let workspaces = Arc::new(Closing { open: FakeWorkspaces(h.files.clone()), closed: AtomicBool::new(false) });
    let memory = Memory::new(Parts {
        store: h.store.clone(),
        clock: h.clock.clone(),
        ids: Arc::new(Sequence::new("other")),
        scanner: Arc::new(Scanner),
        workspaces: workspaces.clone(),
        events: h.events.clone(),
        limits: Limits::default(),
    });
    let previews = Previews::new(h.clock.clone());
    previews.preview(&memory, "p".to_owned(), "ws-1".to_owned(), file, |_| ()).await.unwrap_or_else(|err| panic!("preview: {err}"));
    let apply = || {
        let input =
            ApplyInput { workspace_id: "ws-1".to_owned(), principal: "app".to_owned(), import_file: String::new(), choices: Vec::new() };
        previews.apply(&memory, "p", input)
    };

    workspaces.closed.store(true, Ordering::SeqCst);
    assert_eq!(apply().await.err().map(|f| f.code()), Some(Code::DeadlineExceeded));
    assert_eq!(h.column("SELECT id FROM workspace_memory_entries").await, Vec::<String>::new());

    workspaces.closed.store(false, Ordering::SeqCst);
    let applied = apply().await.unwrap_or_else(|err| panic!("apply: {err}"));
    // Only the file that cannot be read is without a hash.
    let hashes: Vec<bool> = applied.written[0].anchors.iter().map(|a| a.content_hash.is_empty()).collect();
    assert_eq!((applied.added, hashes), (1, vec![false, true]));
}
