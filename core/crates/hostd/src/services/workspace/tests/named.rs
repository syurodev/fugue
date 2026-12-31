//! The named search of `FindWorkspaceFiles` over records that stand in for the sessions (FUG-710).

use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::time::Instant;

use super::super::named::{Begun, NamedRecords};
use super::*;
use crate::services::transcript::Scan;

#[derive(Default)]
struct Said {
    workspace: String,
    /// Set by a lock that comes while the search runs.
    locks: Arc<AtomicBool>,
    reads: Arc<AtomicUsize>,
    /// How much the scan of the session is said to have seen.
    scan: Arc<Mutex<Option<Scan>>>,
}

impl NamedRecords for Said {
    fn begin(&self, _: String) -> BoxFuture<'static, RpcResult<Option<Begun>>> {
        let (workspace_id, locks) = (self.workspace.clone(), Arc::clone(&self.locks));
        let begun = Begun { workspace_id, still: Box::new(move || !locks.load(Ordering::Acquire)) };
        async move { Ok(Some(begun)) }.boxed()
    }

    fn folders(&self, _: String, _: String) -> BoxFuture<'static, RpcResult<Vec<String>>> {
        self.reads.fetch_add(1, Ordering::AcqRel);
        async { Ok(Vec::new()) }.boxed()
    }

    fn touched(&self, _: String, _: String, _: Instant) -> BoxFuture<'static, RpcResult<(Vec<String>, Scan)>> {
        self.reads.fetch_add(1, Ordering::AcqRel);
        let scan = self.scan.lock().unwrap().unwrap_or(Scan::Whole);
        async move { Ok((Vec::new(), scan)) }.boxed()
    }
}

struct Searched {
    fx: Fixture,
    caller: Caller,
    workspace: String,
    locks: Arc<AtomicBool>,
    reads: Arc<AtomicUsize>,
    scan: Arc<Mutex<Option<Scan>>>,
}

impl Searched {
    async fn new(name: &str) -> Self {
        let fx = Fixture::new(name);
        let caller = fx.connect(1);
        let workspace = fx.with_repo(caller).await.id;
        let said = Said { workspace: workspace.clone(), ..Said::default() };
        let (locks, reads, scan) = (Arc::clone(&said.locks), Arc::clone(&said.reads), Arc::clone(&said.scan));
        fx.host.serve_named_from(Box::new(said));
        Self { fx, caller, workspace, locks, reads, scan }
    }

    fn find(&self, name: &str) -> impl std::future::Future<Output = RpcResult<pb::FindWorkspaceFilesResponse>> {
        let named =
            pb::NamedInSession { session_id: "s".to_owned(), item_id: "i".to_owned(), root_name: "repo".to_owned(), ..Default::default() };
        let request = pb::FindWorkspaceFilesRequest {
            workspace_id: self.workspace.clone(),
            query: name.to_owned(),
            named: Some(named).into(),
            ..Default::default()
        };
        Arc::clone(&self.fx.host).find_files(self.caller, request)
    }
}

#[tokio::test]
async fn a_file_that_lies_where_its_name_says_reads_nothing_of_the_session() {
    let on = Searched::new("named-written").await;
    fs::write(on.fx.repo().join("here.md"), "1").unwrap();
    let found = on.find("here.md").await.unwrap();
    assert_eq!((found.files.len(), found.named, found.confirm, found.unfinished), (1, true, false, false));
    assert_eq!(on.reads.load(Ordering::Acquire), 0);
    assert!(on.find("not-here.md").await.unwrap().files.is_empty());
    assert_eq!(on.reads.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn a_lock_that_comes_while_it_searches_gives_nothing() {
    let on = Searched::new("named-locked").await;
    fs::write(on.fx.repo().join("here.md"), "1").unwrap();
    on.locks.store(true, Ordering::Release);
    let refused = on.find("here.md").await.unwrap_err();
    assert_eq!(refused.code().as_str(), "failed_precondition");
}

#[tokio::test]
async fn quick_open_does_not_wait_behind_a_named_search_and_one_nobody_waits_for_walks_nothing() {
    let on = Searched::new("named-lane").await;
    fs::write(on.fx.repo().join("f"), "1").unwrap();
    // The loads and the threads of the three steps, up to the thread of the last.
    let mut stuck = on.fx.hang.arm(&on.workspace, 5);
    let search = tokio::spawn(on.find("missing.md"));
    stuck.reached().await;
    let typed = pb::FindWorkspaceFilesRequest { workspace_id: on.workspace.clone(), query: "f".to_owned(), ..Default::default() };
    let quick = Arc::clone(&on.fx.host).find_files(on.caller, typed);
    assert_eq!(tokio::time::timeout(BOUND, quick).await.unwrap().unwrap().files.len(), 1);
    on.fx.host.watch.index.clear();
    search.abort();
    assert!(search.await.unwrap_err().is_cancelled());
    drop(stuck);
    // Once the lane is free the thread of the search has ended.
    on.fx.host.work.run(&on.workspace, Lane::Named, BOUND, || ()).await.unwrap();
    assert_eq!(on.fx.host.watch.index.held(), 0, "the dropped search walked the root");
}

#[tokio::test]
async fn a_name_over_the_limit_is_refused() {
    let on = Searched::new("named-long").await;
    let refused = on.find(&"n".repeat(257)).await.unwrap_err();
    assert_eq!(refused.code().as_str(), "invalid_argument");
}

#[tokio::test]
async fn a_scan_that_did_not_see_everything_is_told_apart_from_a_file_that_is_not_there() {
    let on = Searched::new("named-scan").await;
    fs::create_dir_all(on.fx.repo().join("sub")).unwrap();
    fs::write(on.fx.repo().join("sub/deep.md"), "1").unwrap();
    let said = async |scan: Scan| {
        *on.scan.lock().unwrap() = Some(scan);
        let none = on.find("missing.md").await.unwrap();
        let one = on.find("deep.md").await.unwrap();
        assert_eq!((none.files.len(), one.files.len()), (0, 1));
        assert!(!none.confirm && !one.unfinished);
        (none.unfinished, one.confirm)
    };
    assert_eq!(said(Scan::Whole).await, (false, false));
    // Out of time: what else was found is picked, not opened.
    assert_eq!(said(Scan::Late).await, (true, true));
    // A long session reaches further back than the scan: that alone does not hold back a file.
    assert_eq!(said(Scan::Older).await, (true, false));
}
