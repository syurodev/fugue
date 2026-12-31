use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::*;
use crate::pb::workspace::FoundFile;

/// Says when the call it is in was dropped.
struct Dropped(Arc<AtomicBool>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[tokio::test]
async fn a_newer_search_of_a_window_drops_the_older_call() {
    let dropped = Arc::new(AtomicBool::new(false));
    let told = Dropped(Arc::clone(&dropped));
    let first = tokio::spawn(unless_asked_again(1, async move {
        let _told = told;
        std::future::pending::<()>().await;
    }));
    tokio::task::yield_now().await;
    // Another window's search is its own.
    assert_eq!(unless_asked_again(2, async { 2 }).await, Some(2));
    assert!(!dropped.load(Ordering::Acquire));
    assert_eq!(unless_asked_again(1, async { 3 }).await, Some(3));
    assert!(matches!(first.await, Ok(None)));
    assert!(dropped.load(Ordering::Acquire));
}

#[test]
fn a_host_that_did_not_read_the_name_gives_only_files_that_end_with_it() {
    let files = ["a/docs/plan.md", "plan.md", "old-plan.md", "docs/plan.md.bak"];
    let files = files.map(|path| FoundFile { path: path.into(), ..Default::default() });
    let ranked = FindWorkspaceFilesResponse { files: files.to_vec(), truncated: true, ..Default::default() };
    let found = named_found("repo", "./plan.md", ranked.clone());
    assert_eq!(found.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["a/docs/plan.md", "plan.md"]);
    assert!(!found.truncated, "the cap of the index is not a list that was cut");
    assert!(found.confirm, "a namesake may be among what the index left out");
    assert!(!named_found("repo", "plan.md", FindWorkspaceFilesResponse { truncated: false, ..ranked.clone() }).confirm);
    let read = FindWorkspaceFilesResponse { named: true, ..ranked };
    let found = named_found("repo", "plan.md", read);
    assert_eq!((found.files.len(), found.truncated), (4, true), "a host that read it is taken at its word");
}

#[test]
fn an_older_host_that_has_no_such_file_leaves_the_path_as_written() {
    let other = FoundFile { path: "docs/plans.md".into(), ..Default::default() };
    let ranked = FindWorkspaceFilesResponse { files: vec![other], truncated: true, ..Default::default() };
    let found = named_found("repo", "./plan.md", ranked);
    assert_eq!(found.files, [FoundPath { root_name: "repo".into(), path: "./plan.md".into() }]);
    assert!(!found.truncated && !found.confirm && !found.unfinished);
    let none = FindWorkspaceFilesResponse { named: true, ..Default::default() };
    assert!(named_found("repo", "plan.md", none).files.is_empty());
}
