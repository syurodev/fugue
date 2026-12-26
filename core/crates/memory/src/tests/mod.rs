//! A memory over a real database in a scratch directory, with a fake clock, readable ids and
//! workspaces whose files are a map.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{Sequence, UuidV7};
use fugue_storage::Store;
use sha2::{Digest, Sha256};

use crate::{
    AddInput, AnchorInput, Author, EventSink, Kind, Limits, Memory, Opening, Parts, Provenance, Scanner, SecretScanner, Time,
    WorkspaceFiles, Workspaces, WrittenEvent,
};

mod formats;
mod guards;
mod import;
mod limits;
mod render;
mod replay;
mod rules;
mod unicode;

pub(crate) type FileMap = Arc<Mutex<HashMap<(String, String), String>>>;

struct FakeWorkspaces(FileMap);

struct FakeWorkspace {
    name: String,
    files: FileMap,
}

impl FakeWorkspaces {
    fn read(&self, workspace_id: &str) -> Result<Box<dyn WorkspaceFiles>, Error> {
        if workspace_id == "unknown" {
            return Err(Error::new(Code::WorkspaceNotFound, "workspace was not found"));
        }
        let name = if workspace_id == "ws-1" { "Workspace: one" } else { workspace_id };
        Ok(Box::new(FakeWorkspace { name: name.to_owned(), files: self.0.clone() }))
    }
}

impl Workspaces for FakeWorkspaces {
    fn open<'a>(&'a self, workspace_id: &'a str) -> Opening<'a> {
        Box::pin(std::future::ready(self.read(workspace_id)))
    }
}

impl WorkspaceFiles for FakeWorkspace {
    fn name(&self) -> &str {
        &self.name
    }

    fn hash(&self, root_name: &str, rel_path: &str) -> Result<String, Error> {
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let content = files.get(&(root_name.to_owned(), rel_path.to_owned()));
        let content = content.ok_or_else(|| Error::new(Code::NotFound, "no such file"))?;
        Ok(Sha256::digest(content.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

#[derive(Default)]
pub(crate) struct Events(pub(crate) Mutex<Vec<WrittenEvent>>);

impl EventSink for Events {
    fn written(&self, event: &WrittenEvent) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(event.clone());
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("fugue-memory-{}-{seq}", std::process::id()));
        let mut private = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(&path).unwrap_or_else(|err| panic!("scratch directory: {err}"));
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Harness {
    pub(crate) memory: Memory,
    pub(crate) files: FileMap,
    pub(crate) clock: Arc<FakeClock>,
    pub(crate) store: Arc<Store>,
    pub(crate) events: Arc<Events>,
    ids: Arc<Sequence>,
    _scratch: Scratch,
}

/// 2026-11-28T12:00:00Z, the start of the Go vectors.
pub(crate) fn start() -> std::time::SystemTime {
    let at = Time::parse_rfc3339("2026-11-28T12:00:00Z").unwrap_or_default();
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(at.secs.unsigned_abs())
}

impl Harness {
    pub(crate) fn new() -> Self {
        Self::with(Limits::default(), Arc::new(Scanner))
    }

    pub(crate) fn with(limits: Limits, scanner: Arc<dyn SecretScanner>) -> Self {
        let scratch = Scratch::new();
        let clock = Arc::new(FakeClock::new(start()));
        let random = Arc::new(fugue_platform::ids::OsRandom);
        let store_ids = UuidV7::new(clock.clone(), random);
        let store = Arc::new(Store::open(&scratch.0, &*clock, &store_ids).unwrap_or_else(|err| panic!("open store: {err}")));
        let files = FileMap::default();
        let events = Arc::new(Events::default());
        let ids = Arc::new(Sequence::new("mem"));
        let memory = Memory::new(Parts {
            store: store.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
            scanner,
            workspaces: Arc::new(FakeWorkspaces(files.clone())),
            events: events.clone(),
            limits,
        });
        Self { memory, files, clock, store, events, ids, _scratch: scratch }
    }

    /// A second memory over the same database, files, clock and ids, with its own limits and
    /// scanner.
    pub(crate) fn sibling(&self, limits: Limits, scanner: Arc<dyn SecretScanner>) -> Memory {
        Memory::new(Parts {
            store: self.store.clone(),
            clock: self.clock.clone(),
            ids: self.ids.clone(),
            scanner,
            workspaces: Arc::new(FakeWorkspaces(self.files.clone())),
            events: self.events.clone(),
            limits,
        })
    }

    pub(crate) fn file(&self, root: &str, path: &str, content: &str) {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.insert((root.to_owned(), path.to_owned()), content.to_owned());
    }

    pub(crate) fn clock_now(&self) -> std::time::SystemTime {
        fugue_platform::clock::Clock::now(&*self.clock)
    }

    /// The first column of every row.
    pub(crate) async fn column(&self, sql: &'static str) -> Vec<String> {
        self.store
            .call(move |conn| {
                let mut statement = conn.prepare(sql).map_err(|err| fugue_storage::db_error("prepare", err))?;
                let rows = statement.query_map([], |row| row.get(0)).map_err(|err| fugue_storage::db_error("query", err))?;
                rows.collect::<Result<_, _>>().map_err(|err| fugue_storage::db_error("row", err))
            })
            .await
            .unwrap_or_else(|err| panic!("query: {err}"))
    }
}

/// A valid note by a person in `workspace`.
pub(crate) fn note(workspace: &str, label: &str) -> AddInput {
    AddInput {
        workspace_id: workspace.to_owned(),
        kind: Some(Kind::Note),
        label: label.to_owned(),
        summary: "The host checks every request.".to_owned(),
        body: "It is a note for the tests.".to_owned(),
        keywords: Vec::new(),
        anchors: Vec::new(),
        author: Author::User,
        provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
    }
}

pub(crate) fn anchor(root: &str, path: &str) -> AnchorInput {
    AnchorInput { root_name: root.to_owned(), rel_path: path.to_owned() }
}
