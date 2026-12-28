//! Whose a pull request is, what a lock stops, and what is asked of `gh` only once (FUG-685).

use std::time::Duration;

use fugue_storage::db_error;

use super::observer::tool;
use super::pulls::{head, head_of, numbers, read, until_decided, until_scanned, view, AUTH, CREATE, URL_7, VIEW_7};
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
        records.link_pulls(&rig.host.core.vault.snapshot(), session, vec![("acme/app".to_owned(), number)]).await.unwrap();
    }
    rig.hold("pr-view");
    rig.card("s-1", true).await;
    until("the view", || rig.calls().iter().any(|call| call == VIEW_7)).await;
    rig.card("s-2", true).await;
    rig.host.core.vault.lock();
    rig.release("pr-view");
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
    rig.hold("pr-list");
    rig.card("own", true).await;
    until("the list", || rig.calls().iter().any(|call| call.starts_with("pr list"))).await;
    rig.host.core.vault.lock();
    rig.release("pr-list");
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
    rig.hold("pr-view");
    rig.commit(tool("s-1", "a", ("Bash", "succeeded"), CREATE, URL_7)).await;
    until("the view", || rig.calls().iter().any(|call| call == VIEW_7)).await;
    rig.commit(tool("s-1", "b", ("Bash", "succeeded"), CREATE, "https://github.com/acme/app/pull/8\n")).await;
    until("the second call is noted", || rig.host.work_items.pulls.noted_all()).await;
    rig.release("pr-view");
    read(&rig.host.work_items).await;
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
    until_decided(&rig).await;
    work.close(WAIT).await;
    assert!(records.unscanned_sessions(1).await.unwrap().is_empty());
    assert_eq!(records.session_pulls("old").await.unwrap().len(), 1);
    assert!(records.session_pulls("late").await.unwrap().is_empty(), "this service did not read its calls");
    rig.stop().await;
}

/// Two sessions of one worktree and branch: a request is the one's that was the last made before it.
#[tokio::test]
async fn a_request_of_a_shared_worktree_is_the_latest_sessions_that_was_there_before_it() {
    let rig = Rig::new().await;
    let heads = [head(11, "2025-01-01T00:00:00Z", false), head(12, "2035-01-01T00:00:00Z", false)];
    rig.answers("head-feat_x.json", &format!("[{}]", heads.join(",")));
    rig.on_branch("first", "feat/x").await;
    rig.on_branch("second", "feat/x").await;
    let born = "UPDATE vendor_sessions SET created_at=CASE session_id WHEN 'first' THEN '2020-01-01T00:00:00Z' \
                ELSE '2030-01-01T00:00:00Z' END";
    rig.host.core.store.call(move |conn| conn.execute(born, []).map_err(|err| db_error("date", err))).await.unwrap();
    for session in ["first", "second"] {
        rig.card(session, true).await;
        read(&rig.host.work_items).await;
    }
    assert_eq!(numbers(&rig.card("first", false).await), [11]);
    assert_eq!(numbers(&rig.card("second", false).await), [12]);
    rig.stop().await;
}

/// A `gh` in line behind another when the vault locks is not started.
#[tokio::test]
async fn a_read_waiting_for_its_turn_at_a_lock_starts_no_gh() {
    let rig = Rig::new().await;
    let (work, _clock) = rig.service(WAIT, &[]);
    rig.session("s-1").await;
    let records = rig.host.core.transcripts.records();
    records.link_pulls(&rig.host.core.vault.snapshot(), "s-1", vec![("acme/app".to_owned(), 7)]).await.unwrap();
    // A refresh of a work item holds the turn.
    rig.hold("any");
    let item = rig.item(&work, "One").await.item_id;
    work.prs.schedule(vec![item]).unwrap();
    until("the refresh asked gh", || !rig.calls().is_empty()).await;
    work.pulls.list("s-1", true).await.unwrap();
    until("the read waits for its turn", || work.prs.gh_queued() == 1).await;
    rig.host.core.vault.lock();
    rig.release("any");
    read(&work).await;
    work.close(WAIT).await;
    let asked = rig.calls().iter().filter(|call| call.as_str() == AUTH).count();
    assert_eq!(asked, 1, "{:?}", rig.calls());
    rig.stop().await;
}

#[tokio::test]
async fn the_pass_goes_on_after_a_session_it_cannot_read_and_ends_after_several_in_a_row() {
    let rig = Rig::new().await;
    rig.host.work_items.pulls.close(WAIT).await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    // Made in this order, and the pass takes the newest first.
    for session in ["last", "x-1", "x-2", "x-3", "x-4", "x-5", "between", "x-0"] {
        rig.session(session).await;
        rig.commit(tool(session, "a", ("Bash", "succeeded"), CREATE, URL_7)).await;
    }
    let broken = "UPDATE vendor_transcript_items SET updated_at=x'00', revision=revision+1 WHERE session_id LIKE 'x-%'";
    rig.host.core.store.call(move |conn| conn.execute(broken, []).map_err(|err| db_error("break", err))).await.unwrap();
    // The host's clock stands still, so the times are written here.
    let aged = "UPDATE vendor_sessions SET created_at='2020-01-01T00:00:0' || rowid || 'Z'";
    rig.host.core.store.call(move |conn| conn.execute(aged, []).map_err(|err| db_error("date", err))).await.unwrap();
    let (work, _clock) = rig.service(WAIT, &[]);
    until("six sessions that cannot be read", || rig.host.log().matches("session pull requests: read a call").count() == 6).await;
    // What the pass noted is decided once it has ended.
    until_decided(&rig).await;
    let records = rig.host.core.transcripts.records();
    assert_eq!(records.session_pulls("between").await.unwrap().len(), 1);
    assert!(records.session_pulls("last").await.unwrap().is_empty());
    let mut unmarked = records.unscanned_sessions(100).await.unwrap();
    unmarked.sort();
    assert_eq!(unmarked, ["last", "x-0", "x-1", "x-2", "x-3", "x-4", "x-5"]);
    work.close(WAIT).await;
    rig.stop().await;
}

/// A call that a lock kept from being looked at is read at the next unlock, also for a session
/// already looked through; a host that ends before that leaves the session to be looked through.
#[tokio::test]
async fn a_call_dropped_by_a_lock_is_read_at_the_next_unlock_or_by_the_next_host() {
    let rig = Rig::new().await;
    rig.host.work_items.pulls.close(WAIT).await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.answers("view-8.json", &view("OPEN", "eight"));
    let records = rig.host.core.transcripts.records();
    rig.session("old").await;
    let (work, _clock) = rig.service(WAIT, &[]);
    until_scanned(&rig).await;
    // Started while this host watched.
    rig.session("late").await;
    let mut calls = Vec::new();
    for session in ["old", "late"] {
        let call = tool(session, "a", ("Bash", "succeeded"), CREATE, URL_7);
        rig.commit(call.clone()).await;
        calls.push(call);
    }
    rig.host.core.vault.lock();
    for call in &calls {
        work.pulls.committed(&call.session_id, call);
    }
    work.close(WAIT).await;
    let mut unmarked = records.unscanned_sessions(10).await.unwrap();
    unmarked.sort();
    assert_eq!(unmarked, ["late", "old"]);

    rig.host.unlock(&rig.app).await;
    let (work, _clock) = rig.service(WAIT, &[]);
    until_scanned(&rig).await;
    let call = tool("old", "b", ("Bash", "succeeded"), CREATE, "https://github.com/acme/app/pull/8\n");
    rig.commit(call.clone()).await;
    rig.host.core.vault.lock();
    work.pulls.committed("old", &call);
    rig.host.unlock(&rig.app).await;
    let linked = async {
        while records.session_pulls("old").await.unwrap().len() < 2 {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), linked).await.unwrap();
    read(&work).await;
    work.close(WAIT).await;
    rig.stop().await;
}

/// Only the repository's own default branch is left out, whatever it is named.
#[tokio::test]
async fn a_worktree_on_main_of_a_repository_with_another_default_branch_is_listed() {
    let rig = Rig::new().await;
    rig.answers("head-main.json", &format!("[{}]", head_of("main", 21, "2099-01-01T00:00:00Z", false)));
    rig.on_branch("own", "main").await;
    rig.card("own", true).await;
    read(&rig.host.work_items).await;
    assert_eq!(numbers(&rig.card("own", false).await), [21]);
    rig.stop().await;
}

/// A link that is new is read, though another session's of the same request was a moment ago.
#[tokio::test]
async fn a_request_linked_to_a_second_session_is_read_for_it_at_once() {
    let rig = Rig::new().await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.session("s-1").await;
    rig.session("s-2").await;
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    rig.ran("s-2", "a", "succeeded", CREATE, URL_7).await;
    let card = rig.card("s-2", false).await;
    assert_eq!(card.pulls[0].additions, 119);
    assert_eq!(rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count(), 2);
    rig.stop().await;
}
