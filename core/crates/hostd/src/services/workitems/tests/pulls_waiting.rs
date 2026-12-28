//! A `gh` that waits for its turn when the vault locks is not started (FUG-685).

use super::pulls::{read, view};
use super::{Rig, WAIT};
use crate::services::served::until;

/// A `gh pr view` that waits for its turn when the vault locks is not started.
#[tokio::test]
async fn a_view_waiting_for_its_turn_at_a_lock_starts_no_gh() {
    let rig = Rig::new().await;
    let (work, _clock) = rig.service(WAIT, &[]);
    rig.session("s-1").await;
    let records = rig.host.core.transcripts.records();
    records.link_pulls(&rig.host.core.vault.snapshot(), "s-1", vec![("acme/app".to_owned(), 7)]).await.unwrap();
    rig.answers("view-7.json", &view("OPEN", "seven"));
    // The sign-in is asked now, so that the next read has only the view to wait for.
    work.pulls.list("s-1", true).await.unwrap();
    read(&work).await;
    records.link_pulls(&rig.host.core.vault.snapshot(), "s-1", vec![("acme/app".to_owned(), 8)]).await.unwrap();
    rig.hold("any");
    let item = rig.item(&work, "One").await.item_id;
    let before = rig.calls().len();
    work.prs.schedule(vec![item]).unwrap();
    until("the refresh asked gh", || rig.calls().len() > before).await;
    work.pulls.list("s-1", true).await.unwrap();
    until("the view waits for its turn", || work.prs.gh_queued() == 1).await;
    rig.host.core.vault.lock();
    rig.release("any");
    read(&work).await;
    work.close(WAIT).await;
    assert!(rig.calls().iter().all(|call| !call.starts_with("pr view 8")), "{:?}", rig.calls());
    rig.stop().await;
}

/// The default branch and the branch's requests, each waiting for its turn at a lock.
#[tokio::test]
async fn the_branch_rule_waiting_for_its_turn_at_a_lock_starts_no_gh() {
    for waits_for in ["repo view", "pr list --state=all --head="] {
        let rig = Rig::new().await;
        let (work, _clock) = rig.service(WAIT, &[]);
        rig.on_branch("own", "feat/x").await;
        rig.session("signed").await;
        // The sign-in is asked now, so that the read below starts with the repository.
        rig.host
            .core
            .transcripts
            .records()
            .link_pulls(&rig.host.core.vault.snapshot(), "signed", vec![("acme/app".to_owned(), 7)])
            .await
            .unwrap();
        rig.answers("view-7.json", &view("OPEN", "seven"));
        work.pulls.list("signed", true).await.unwrap();
        read(&work).await;
        let item = rig.item(&work, "One").await.item_id;
        let before = rig.calls().len();
        let heads = waits_for != "repo view";
        if heads {
            // The repository is held, and the refresh gets in line behind it.
            rig.hold("repo-view");
            work.pulls.list("own", true).await.unwrap();
            until("the repository", || rig.calls().len() > before).await;
            work.prs.schedule(vec![item]).unwrap();
            until("the refresh waits", || work.prs.gh_queued() == 1).await;
            // Then the refresh is held, and the branch's requests wait behind it.
            rig.hold("any");
            let asked = rig.calls().len();
            rig.release("repo-view");
            until("the refresh asked gh", || rig.calls().len() > asked).await;
        } else {
            rig.hold("any");
            work.prs.schedule(vec![item]).unwrap();
            until("the refresh asked gh", || rig.calls().len() > before).await;
            work.pulls.list("own", true).await.unwrap();
        }
        let asked = rig.calls().len();
        until("the read waits for its turn", || work.prs.gh_queued() == 1).await;
        rig.host.core.vault.lock();
        rig.release("any");
        read(&work).await;
        work.close(WAIT).await;
        let started = rig.calls()[asked..].iter().any(|call| call.starts_with(waits_for));
        assert!(!started, "{waits_for}: {:?}", rig.calls());
        rig.stop().await;
    }
}
