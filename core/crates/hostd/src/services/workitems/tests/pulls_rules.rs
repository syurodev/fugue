//! Whose a pull request is, what a lock stops, and what is asked of `gh` only once (FUG-685).

use std::time::Duration;

use super::observer::tool;
use super::pulls::{head, head_of, numbers, read, until_scanned, view, AUTH, CREATE, URL_7, VIEW_7};
use super::{Rig, WAIT};
use crate::services::served::until;

/// The branch of the checkout the user works in too says nothing of who opened a request.
#[tokio::test]
async fn the_branch_rule_takes_only_the_users_own_requests_of_a_session_with_its_own_worktree() {
    let rig = Rig::new().await;
    let later = "2099-01-01T00:00:00Z";
    let everyones = [head(14, later, false), head(11, later, false)];
    rig.answers("head-feat_x.json", &format!("[{}]", everyones.join(",")));
    let mine = [head(11, later, false), head_of("feat/x-too", 15, later, false)];
    rig.answers("head-feat_x-mine.json", &format!("[{}]", mine.join(",")));
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.on_checkout("shared", "feat/x", "").await;
    rig.card("shared", true).await;
    read(&rig.host.work_items).await;
    assert!(rig.card("shared", false).await.pulls.is_empty());
    assert!(rig.calls().iter().all(|call| !call.starts_with("pr list")), "{:?}", rig.calls());

    // A link reads what it linked; the branch is asked about when a card opens.
    rig.on_branch("own", "feat/x").await;
    rig.ran("own", "a", "succeeded", CREATE, URL_7).await;
    assert!(rig.calls().iter().all(|call| !call.starts_with("pr list")), "{:?}", rig.calls());
    rig.card("own", true).await;
    read(&rig.host.work_items).await;
    assert_eq!(numbers(&rig.card("own", false).await), [11, 7], "neither another's nor one of another branch");
    assert!(rig.calls().iter().any(|call| call.contains("--author=@me")));
    rig.stop().await;
}

#[tokio::test]
async fn a_lock_stops_a_read_in_hand_and_the_one_in_line_and_nothing_is_written() {
    let rig = Rig::new().await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.answers("view-8.json", &view("OPEN", "eight"));
    let records = rig.host.core.transcripts.records();
    for (session, number) in [("s-1", 7), ("s-2", 8)] {
        rig.session(session).await;
        records.link_pulls(session, vec![("acme/app".to_owned(), number)]).await.unwrap();
    }
    rig.answers("slow-view", "1");
    rig.card("s-1", true).await;
    until("the view", || rig.calls().iter().any(|call| call == VIEW_7)).await;
    rig.card("s-2", true).await;
    rig.host.core.vault.lock();
    read(&rig.host.work_items).await;
    assert_eq!(rig.calls(), [AUTH, VIEW_7]);
    for session in ["s-1", "s-2"] {
        assert_eq!(records.session_pulls(session).await.unwrap()[0].state, "", "{session}");
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_lock_while_the_branch_is_listed_links_nothing() {
    let rig = Rig::new().await;
    rig.answers("head-feat_x.json", &format!("[{}]", head(11, "2099-01-01T00:00:00Z", false)));
    rig.on_branch("own", "feat/x").await;
    rig.answers("slow-list", "1");
    rig.card("own", true).await;
    until("the list", || rig.calls().iter().any(|call| call.starts_with("pr list"))).await;
    rig.host.core.vault.lock();
    read(&rig.host.work_items).await;
    assert!(rig.host.core.transcripts.records().session_pulls("own").await.unwrap().is_empty());
    rig.stop().await;
}

#[tokio::test]
async fn a_link_made_while_its_session_is_read_is_read_after_it() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.answers("view-8.json", &view("OPEN", "eight"));
    rig.answers("slow-view", "1");
    rig.commit(tool("s-1", "a", ("Bash", "succeeded"), CREATE, URL_7)).await;
    until("the view", || rig.calls().iter().any(|call| call == VIEW_7)).await;
    rig.ran("s-1", "b", "succeeded", CREATE, "https://github.com/acme/app/pull/8\n").await;
    let card = rig.card("s-1", false).await;
    assert_eq!(card.pulls.iter().map(|pull| pull.title.as_str()).collect::<Vec<_>>(), ["eight", "seven"]);
    rig.stop().await;
}

#[tokio::test]
async fn a_failed_sign_in_check_and_a_repository_elsewhere_are_answers_that_hold() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    rig.on_branch("own", "feat/x").await;
    let open = || async {
        work.pulls.list("own", true).await.unwrap();
        read(&work).await;
    };
    rig.answers("auth-killed", "");
    open().await;
    open().await;
    assert_eq!(rig.calls(), [AUTH], "a check that failed is not asked again at once");
    rig.forget("auth-killed");
    rig.answers("elsewhere", "");
    clock.advance(Duration::from_secs(30));
    open().await;
    let asked = rig.calls().len();
    clock.advance(Duration::from_secs(60));
    open().await;
    assert_eq!(rig.calls().len(), asked, "no repository of GitHub is not a failure to try again");
    assert!(!rig.host.log().contains("not a GitHub repository"), "{}", rig.host.log());
    work.close(WAIT).await;
    rig.stop().await;
}

/// What ran while the host watched is not read a second time from the store.
#[tokio::test]
async fn a_session_started_while_the_host_watched_is_not_looked_through_again() {
    let rig = Rig::new().await;
    rig.host.work_items.pulls.close(WAIT).await;
    let records = rig.host.core.transcripts.records();
    rig.session("old").await;
    rig.commit(tool("old", "a", ("Bash", "succeeded"), CREATE, URL_7)).await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    let (work, _clock) = rig.service(WAIT, &[]);
    until_scanned(&rig).await;
    rig.session("late").await;
    rig.commit(tool("late", "a", ("Bash", "succeeded"), CREATE, URL_7)).await;
    work.close(WAIT).await;
    assert!(records.unscanned_sessions(1).await.unwrap().is_empty());
    assert_eq!(records.session_pulls("old").await.unwrap().len(), 1);
    assert!(records.session_pulls("late").await.unwrap().is_empty(), "this service did not read its calls");
    rig.stop().await;
}
