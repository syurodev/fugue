//! Workspace memory over this service: the files of an import preview are not waited for.

use fugue_memory::{AddInput, AnchorInput, Author, Kind, Provenance};
use fugue_platform::errcode::Code;

use super::*;
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::memory;

#[tokio::test]
async fn an_import_preview_does_not_wait_on_an_anchored_file_that_hangs() {
    let fx = Fixture::waiting("memory-hang", Duration::from_millis(500));
    let workspace = fx.with_repo(fx.connect(1)).await;
    fs::write(fx.repo().join("f"), "1").unwrap();
    let euid = fugue_rpc::current_euid().unwrap();
    let logger = Arc::new(HostLogger::open(&fx.dir.join("data"), euid, LogLevel::Debug).unwrap());
    let host = memory::open(&fx.store, Arc::clone(&fx.host), &fx.hub, &logger).await.unwrap();
    let (memory, previews) = host.parts();
    let input = AddInput {
        workspace_id: workspace.id.clone(),
        kind: Some(Kind::Note),
        label: "anchored".to_owned(),
        summary: "The host checks every request.".to_owned(),
        body: "It is a note for the tests.".to_owned(),
        keywords: Vec::new(),
        anchors: vec![AnchorInput { root_name: "repo".to_owned(), rel_path: "f".to_owned() }],
        author: Author::User,
        provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
    };
    memory.add(input).await.unwrap();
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
