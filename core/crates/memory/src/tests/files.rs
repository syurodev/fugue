//! An apply needs its workspace, and answers with what its files are once it has written.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Sequence;

use super::{anchor, note, FakeWorkspaces, Harness};
use crate::{ApplyInput, Freshness, Limits, Memory, Opening, Parts, Previews, Scanner, WorkspaceFiles, Workspaces};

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

/// What happens to an anchored file after its first hash.
#[derive(Clone)]
enum Then {
    Changes,
    /// The next hash waits for the sender of this to be dropped.
    Hangs(Arc<Mutex<mpsc::Receiver<()>>>),
}

/// The workspaces of the harness, whose files do `then` after they were read once.
struct Moving {
    open: FakeWorkspaces,
    then: Then,
    reads: Arc<AtomicUsize>,
}

struct MovingWorkspace {
    inner: Box<dyn WorkspaceFiles>,
    files: super::FileMap,
    then: Then,
    reads: Arc<AtomicUsize>,
}

impl Workspaces for Moving {
    fn open<'a>(&'a self, workspace_id: &'a str) -> Opening<'a> {
        let opened = self.open.read(workspace_id).map(|inner| {
            let (files, then, reads) = (self.open.0.clone(), self.then.clone(), self.reads.clone());
            Box::new(MovingWorkspace { inner, files, then, reads }) as Box<dyn WorkspaceFiles>
        });
        Box::pin(std::future::ready(opened))
    }
}

impl WorkspaceFiles for MovingWorkspace {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn hash(&self, root_name: &str, rel_path: &str) -> Result<String, Error> {
        let first = self.reads.fetch_add(1, Ordering::SeqCst) == 0;
        if let (false, Then::Hangs(held)) = (first, &self.then) {
            let _released = held.lock().unwrap_or_else(PoisonError::into_inner).recv();
        }
        let hash = self.inner.hash(root_name, rel_path);
        if matches!(self.then, Then::Changes) {
            let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
            files.insert((root_name.to_owned(), rel_path.to_owned()), "package b".to_owned());
        }
        hash
    }
}

/// The freshness an apply answers with, over files that do `then`.
async fn applied_over(then: Then) -> Freshness {
    let source = Harness::new();
    source.file("repo", "a.go", "package a");
    let mut input = note("ws-1", "anchored");
    input.anchors = vec![anchor("repo", "a.go")];
    source.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}"));
    let file = source.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"));

    let h = Harness::new();
    h.file("repo", "a.go", "package a");
    let memory = Memory::new(Parts {
        store: h.store.clone(),
        clock: h.clock.clone(),
        ids: Arc::new(Sequence::new("other")),
        scanner: Arc::new(Scanner),
        workspaces: Arc::new(Moving { open: FakeWorkspaces(h.files.clone()), then, reads: Arc::default() }),
        events: h.events.clone(),
        limits: Limits { file_time: Duration::from_millis(100), ..Limits::default() },
    });
    let previews = Previews::new(h.clock.clone());
    previews.preview(&memory, "p".to_owned(), "ws-1".to_owned(), file, |_| ()).await.unwrap_or_else(|err| panic!("preview: {err}"));
    let input =
        ApplyInput { workspace_id: "ws-1".to_owned(), principal: "app".to_owned(), import_file: String::new(), choices: Vec::new() };
    let applied = tokio::time::timeout(Duration::from_secs(10), previews.apply(&memory, "p", input)).await;
    let applied = applied.unwrap_or_else(|_| panic!("apply waits")).unwrap_or_else(|err| panic!("apply: {err}"));
    applied.written[0].freshness
}

#[tokio::test]
async fn an_apply_answers_with_what_the_files_are_after_its_writes() {
    assert_eq!(applied_over(Then::Changes).await, Freshness::Stale);
    // What is written is answered, also when the files stop answering.
    let (release, held) = mpsc::channel();
    assert_eq!(applied_over(Then::Hangs(Arc::new(Mutex::new(held)))).await, Freshness::Stale);
    drop(release);
}
