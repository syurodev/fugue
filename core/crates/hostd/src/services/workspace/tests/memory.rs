//! Workspace memory over this service, on a workspace whose files do not answer.

use fugue_memory::{AddInput, AnchorInput, Author, Kind, ListFilter, Provenance, SearchInput, VerifyInput};
use fugue_platform::errcode::Code;

use super::*;
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::memory::{self, MemoryHost};

async fn served(fx: &Fixture) -> Arc<MemoryHost> {
    let euid = fugue_rpc::current_euid().unwrap();
    let logger = Arc::new(HostLogger::open(&fx.dir.join("data"), euid, LogLevel::Debug).unwrap());
    memory::open(&fx.store, Arc::clone(&fx.host), &fx.hub, &logger).await.unwrap()
}

/// A note of a person, anchored to these files of the root `repo`.
fn note(workspace: &str, anchored: &[&str]) -> AddInput {
    let anchor = |path: &&str| AnchorInput { root_name: "repo".to_owned(), rel_path: (*path).to_owned() };
    AddInput {
        workspace_id: workspace.to_owned(),
        kind: Some(Kind::Note),
        label: "a note".to_owned(),
        summary: "The host checks every request.".to_owned(),
        body: "It is a note for the tests.".to_owned(),
        keywords: Vec::new(),
        anchors: anchored.iter().map(anchor).collect(),
        author: Author::Agent,
        provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
    }
}

/// With nothing anchored, memory is read and written without a look at the workspace.
#[tokio::test]
async fn memory_without_anchors_does_not_wait_on_a_workspace_that_hangs() {
    let fx = Fixture::new("memory-unanchored");
    let workspace = fx.with_repo(fx.connect(1)).await;
    let host = served(&fx).await;
    let (memory, _) = host.parts();
    let id = workspace.id.clone();
    let added = memory.add(note(&id, &[])).await.unwrap();
    // Any load of the workspace from here on stops.
    let _stuck = fx.hang.arm(&workspace.id, 0);
    let calls = async {
        let filter = ListFilter { workspace_id: id.clone(), ..ListFilter::default() };
        assert_eq!(memory.list(filter).await.unwrap().len(), 1);
        assert_eq!(memory.get(&id, &added.id).await.unwrap().id, added.id);
        assert_eq!(memory.get_by_label(&id, "a note").await.unwrap().id, added.id);
        let search = SearchInput { workspace_id: id.clone(), query: "note".to_owned(), ..SearchInput::default() };
        assert_eq!(memory.search(search).await.unwrap().results.len(), 1);
        assert_eq!(memory.overview(&id).await.unwrap().lines.len(), 1);
        let verify = VerifyInput {
            workspace_id: id.clone(),
            id: added.id.clone(),
            expected_revision: added.revision,
            provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
        };
        assert!(memory.verify(verify).await.unwrap().verified);
    };
    // A load would be waited for for seconds.
    tokio::time::timeout(Duration::from_secs(2), calls).await.unwrap();
}

#[tokio::test]
async fn an_import_preview_does_not_wait_on_an_anchored_file_that_hangs() {
    let fx = Fixture::waiting("memory-hang", Duration::from_millis(500));
    let workspace = fx.with_repo(fx.connect(1)).await;
    fs::write(fx.repo().join("f"), "1").unwrap();
    let host = served(&fx).await;
    let (memory, previews) = host.parts();
    memory.add(note(&workspace.id, &["f"])).await.unwrap();
    let file = memory.export(&workspace.id).await.unwrap();
    let build = |name: &str| {
        previews.preview(memory, name.to_owned(), workspace.id.clone(), file.clone(), |shown| {
            shown.items.iter().filter_map(|item| item.local.as_ref()).map(|local| local.freshness).collect::<Vec<_>>()
        })
    };

    // Two loads of the workspace come before the file is read.
    let mut stuck = fx.hang.arm(&workspace.id, 2);
    let both = async { tokio::join!(build("first"), stuck.reached()) };
    let (first, ()) = tokio::time::timeout(BOUND, both).await.unwrap();
    assert_eq!(first.unwrap_err().code(), Code::DeadlineExceeded);
    // The thread that reads the file is still stuck, and the next preview is built.
    let second = tokio::time::timeout(BOUND, build("second")).await.unwrap().unwrap();
    assert_eq!(second, [fugue_memory::Freshness::Fresh]);
    drop(stuck);
}
