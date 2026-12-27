//! The branch and linked worktree a session records, and how they leave the host.

#![allow(clippy::disallowed_methods)]

use std::fs;

use fugue_proto::generated::fugue::vendors::v1 as pb;

use super::*;
use crate::services::vendor::PendingRequests;

struct Nothing;

impl PendingRequests for Nothing {
    fn pending(&self) -> (Vec<String>, u64) {
        (Vec::new(), 0)
    }
}

/// Makes the root of the workspace a linked worktree on `branch` and returns its folder.
fn linked_on(data: &Data, branch: &str) -> String {
    let git_dir = data.dir.join("main/.git/worktrees/repo");
    fs::create_dir_all(&git_dir).unwrap();
    fs::write(git_dir.join("HEAD"), format!("ref: refs/heads/{branch}\n")).unwrap();
    fs::write(git_dir.join("commondir"), "../..\n").unwrap();
    fs::write(data.dir.join("repo/.git"), format!("gitdir: {}\n", git_dir.display())).unwrap();
    fs::canonicalize(data.dir.join("repo")).unwrap().to_str().unwrap().to_owned()
}

async fn listed(host: &Host) -> (String, String) {
    let view = host.service.list().await.unwrap().0.remove(0);
    (view.branch, view.worktree_path)
}

/// The branch and worktree folder of each branch row.
async fn branch_rows(host: &Host) -> Vec<(String, String)> {
    let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
    let tree = host.service.session_tree(&Nothing, request).await.unwrap();
    let rows = tree.open.into_iter().filter(|node| !node.branch.is_empty() && node.session.as_option().is_none());
    rows.map(|node| (node.branch, node.worktree_folder)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_keeps_the_branch_and_worktree_it_started_in() {
    let data = Data::new().await;
    let worktree = linked_on(&data, "feat/side");
    let host = Host::over(data, Arc::default()).await;
    let session = host.session().await;
    let expected = ("feat/side".to_owned(), worktree);
    assert_eq!(listed(&host).await, expected);
    assert_eq!(branch_rows(&host).await, [("feat/side".to_owned(), "repo".to_owned())]);

    // Read at the start only: a resume keeps what is stored.
    linked_on(&host.data, "other");
    host.report_handle(&session).await;
    host.service.close_command("close-1", &session).await.unwrap();
    let resumed = host.service.resume_command("resume-1", &session, host.target()).await.unwrap();
    assert_eq!((resumed.branch, resumed.worktree_path), expected);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_branch_leaves_the_host_masked_or_not_at_all() {
    let data = Data::new().await;
    let worktree = linked_on(&data, &format!("feat/{SECRET}"));
    let host = Host::over(data, Arc::default()).await;
    let view = host.service.start_command("start-1", "claude", host.target()).await.unwrap();
    for branch in [view.branch, listed(&host).await.0, branch_rows(&host).await.remove(0).0] {
        assert!(branch.starts_with("feat/") && !branch.contains(SECRET), "{branch}");
    }
    assert_eq!(listed(&host).await.1, worktree);
    host.data.vault.lock();
    assert_eq!(listed(&host).await, (String::new(), String::new()));
    assert!(branch_rows(&host).await.is_empty());
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_cannot_be_read_fails_no_start() {
    let data = Data::new().await;
    let head = data.dir.join("repo/.git/HEAD");
    fs::create_dir_all(data.dir.join("repo/.git")).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(head).status().unwrap().success());
    let host = Host::over(data, Arc::default()).await;
    let session = host.session().await;
    assert_eq!(host.state(&session).await, "ready");
    assert_eq!(listed(&host).await, (String::new(), String::new()));
    host.stop().await;
}
