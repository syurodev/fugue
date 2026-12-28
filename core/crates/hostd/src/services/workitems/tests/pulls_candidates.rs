//! What a call may have created is a link only when GitHub says it was created while the call ran,
//! and whose it is then (FUG-685).

use std::time::Duration;

use fugue_storage::db_error;

use super::observer::tool;
use super::pulls::{head, numbers, read, until_decided, view, view_by, AUTH, CREATE, RAN_AT, REPO, URL_7, USER, VIEW_7};
use super::{Rig, WAIT};
use crate::services::served::until;

async fn candidates(rig: &Rig, session: &str) -> usize {
    rig.host.core.transcripts.records().candidates(session).await.unwrap().len()
}

/// Whatever the script around it did, the address of a request made long before the call is not
/// the call's: it was viewed, or `gh` said that it was there already.
#[tokio::test]
async fn a_request_that_was_there_before_the_call_is_not_linked_whatever_the_script() {
    let rig = Rig::new().await;
    rig.answers("view-7.json", &view_by("OPEN", "old", "2026-11-02T09:00:00Z", "me"));
    let scripts = [
        "gh pr create --fill 2>&1 | tail -1",
        "gh pr view 7 --json url -q .url || gh pr create --fill",
        "./scripts/test || gh pr create --fill; gh pr view --json url -q .url",
        "gh pr create --fill | grep -o 'https://.*'; gh pr list | grep -o 'https://.*'",
        "git rebase -x 'gh pr create --fill' HEAD~1; echo $URL",
        "out=$(gh pr create --fill >&2); gh pr view --json url -q .url",
    ];
    rig.session("s-1").await;
    for (at, script) in scripts.iter().enumerate() {
        let input = serde_json::json!({ "command": script }).to_string();
        rig.ran("s-1", &format!("c{at}"), "succeeded", &input, URL_7).await;
        assert_eq!(candidates(&rig, "s-1").await, 0, "{script}: dropped for good");
    }
    let card = rig.card("s-1", true).await;
    assert_eq!((card.pulls.len(), card.hidden), (0, 0));
    assert_eq!(rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count(), scripts.len());
    rig.stop().await;
}

#[tokio::test]
async fn a_created_request_is_linked_however_the_script_printed_its_address() {
    let rig = Rig::new().await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.session("s-1").await;
    rig.ran("s-1", "a", "succeeded", r#"{"command":"out=$(gh pr create --fill); echo \"$out\""}"#, URL_7).await;
    assert_eq!(numbers(&rig.card("s-1", false).await), [7]);
    rig.stop().await;
}

/// The window is the call's start and end, each widened by two minutes, and the author the one
/// signed in.
#[tokio::test]
async fn the_time_and_the_author_decide() {
    let rig = Rig::new().await;
    let made = [
        (1, "2026-11-02T09:57:59Z", "me", false),
        (2, "2026-11-02T09:58:00Z", "me", true),
        (3, "2026-11-02T10:02:00Z", "ME", true),
        (4, "2026-11-02T10:02:01Z", "me", false),
        (5, RAN_AT, "someone-else", false),
    ];
    for (number, created, author, linked) in made {
        let session = format!("s-{number}");
        rig.session(&session).await;
        rig.answers(&format!("view-{number}.json"), &view_by("OPEN", "t", created, author));
        rig.ran(&session, "a", "succeeded", CREATE, &format!("https://github.com/acme/app/pull/{number}\n")).await;
        let card = rig.card(&session, false).await;
        assert_eq!(card.pulls.len(), usize::from(linked), "{created} by {author}");
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_request_of_another_repository_is_not_asked_about() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.ran("s-1", "a", "succeeded", CREATE, "https://github.com/other/app/pull/7\n").await;
    assert_eq!(rig.calls(), [AUTH, REPO]);
    assert_eq!(candidates(&rig, "s-1").await, 0);
    rig.stop().await;
}

/// Until GitHub answered it is neither shown nor counted, and it is asked again only after a
/// while.
#[tokio::test]
async fn what_gh_cannot_say_yet_waits_uncounted() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.answers("logged-out", "");
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    let card = rig.card("s-1", false).await;
    assert_eq!((card.pulls.len(), card.hidden, candidates(&rig, "s-1").await), (0, 0, 1));
    assert_eq!(rig.host.core.transcripts.records().pull_summaries().await.unwrap().len(), 0);

    // Another host, which has a clock of its own to move.
    let (work, clock) = rig.service(WAIT, &[]);
    let open = || async {
        work.pulls.list("s-1", true).await.unwrap();
        read(&work).await;
    };
    rig.forget("logged-out");
    // No view yet: `gh` fails for it.
    open().await;
    let asked = rig.calls().len();
    open().await;
    assert_eq!((rig.calls().len(), candidates(&rig, "s-1").await), (asked, 1), "not asked again at once");
    rig.answers("view-7.json", &view("OPEN", "seven"));
    clock.advance(Duration::from_secs(30));
    open().await;
    assert_eq!(numbers(&work.pulls.list("s-1", false).await.unwrap()), [7]);
    assert_eq!(candidates(&rig, "s-1").await, 0);
    work.close(WAIT).await;
    rig.stop().await;
}

/// A later call of the session asks about its own request, not again about the one that just
/// failed.
#[tokio::test]
async fn a_new_call_does_not_ask_again_about_one_that_just_failed() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    rig.answers("view-8.json", &view("OPEN", "eight"));
    rig.ran("s-1", "b", "succeeded", CREATE, "https://github.com/acme/app/pull/8\n").await;
    assert_eq!(numbers(&rig.card("s-1", false).await), [8]);
    assert_eq!(rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count(), 1);
    rig.stop().await;
}

/// After an unlock, or at a start, only some sessions are put in line; the rest are decided when
/// their cards open.
#[tokio::test]
async fn a_start_asks_about_a_bounded_number_of_sessions() {
    let rig = Rig::new().await;
    rig.host.work_items.pulls.close(WAIT).await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    for at in 0..13 {
        rig.session(&format!("s-{at}")).await;
        rig.commit(tool(&format!("s-{at}"), "a", ("Bash", "succeeded"), CREATE, URL_7)).await;
    }
    let (work, _clock) = rig.service(WAIT, &[]);
    let records = rig.host.core.transcripts.records();
    until("the first views", || rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count() >= 10).await;
    read(&work).await;
    assert_eq!(records.candidate_sessions(100).await.unwrap().len(), 3);
    assert_eq!(rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count(), 10);
    assert_eq!(rig.calls().iter().filter(|call| call.as_str() == USER).count(), 1, "who is signed in is kept");
    let left = records.candidate_sessions(1).await.unwrap().remove(0);
    work.pulls.list(&left, true).await.unwrap();
    read(&work).await;
    assert_eq!(numbers(&work.pulls.list(&left, false).await.unwrap()), [7]);
    work.close(WAIT).await;
    rig.stop().await;
}

/// Two sessions of one worktree and branch, the second made after the first and before the
/// request: by the branch alone it would be the second's.
async fn shared_worktree(rig: &Rig) {
    rig.answers("head-feat_x.json", &format!("[{}]", head(7, RAN_AT, false)));
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.on_branch("first", "feat/x").await;
    rig.on_branch("second", "feat/x").await;
    let born = "UPDATE vendor_sessions SET created_at=CASE session_id WHEN 'first' THEN '2020-01-01T00:00:00Z' \
                ELSE '2021-01-01T00:00:00Z' END";
    rig.host.core.store.call(move |conn| conn.execute(born, []).map_err(|err| db_error("date", err))).await.unwrap();
}

#[tokio::test]
async fn the_branch_rule_leaves_a_request_to_the_session_whose_call_created_it() {
    let rig = Rig::new().await;
    shared_worktree(&rig).await;
    rig.ran("first", "a", "succeeded", CREATE, URL_7).await;
    rig.card("second", true).await;
    read(&rig.host.work_items).await;
    assert!(rig.calls().iter().any(|call| call.starts_with("pr list")));
    assert!(rig.card("second", false).await.pulls.is_empty());
    assert_eq!(numbers(&rig.card("first", false).await), [7]);
    rig.stop().await;
}

#[tokio::test]
async fn a_call_takes_its_request_from_the_session_that_had_it_by_the_branch() {
    let rig = Rig::new().await;
    shared_worktree(&rig).await;
    rig.card("second", true).await;
    read(&rig.host.work_items).await;
    assert_eq!(numbers(&rig.card("second", false).await), [7]);
    rig.ran("first", "a", "succeeded", CREATE, URL_7).await;
    until_decided(&rig).await;
    assert!(rig.card("second", false).await.pulls.is_empty());
    assert_eq!(numbers(&rig.card("first", false).await), [7]);
    rig.stop().await;
}

/// A `gh pr view` that waits for its turn when the vault locks is not started.
#[tokio::test]
async fn a_view_waiting_for_its_turn_at_a_lock_starts_no_gh() {
    let rig = Rig::new().await;
    let (work, _clock) = rig.service(WAIT, &[]);
    rig.session("s-1").await;
    let records = rig.host.core.transcripts.records();
    records.link_pulls("s-1", vec![("acme/app".to_owned(), 7)]).await.unwrap();
    rig.answers("view-7.json", &view("OPEN", "seven"));
    // The sign-in is asked now, so that the next read has only the view to wait for.
    work.pulls.list("s-1", true).await.unwrap();
    read(&work).await;
    records.link_pulls("s-1", vec![("acme/app".to_owned(), 8)]).await.unwrap();
    rig.answers("slow", "1");
    let item = rig.item(&work, "One").await.item_id;
    let before = rig.calls().len();
    work.prs.schedule(vec![item]).unwrap();
    until("the refresh asked gh", || rig.calls().len() > before).await;
    work.pulls.list("s-1", true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.host.core.vault.lock();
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
        rig.host.core.transcripts.records().link_pulls("signed", vec![("acme/app".to_owned(), 7)]).await.unwrap();
        rig.answers("view-7.json", &view("OPEN", "seven"));
        work.pulls.list("signed", true).await.unwrap();
        read(&work).await;
        let item = rig.item(&work, "One").await.item_id;
        let before = rig.calls().len();
        let heads = waits_for != "repo view";
        if heads {
            // The repository answers slowly; the refresh gets in line behind it.
            rig.answers("slow-repo", "1");
            work.pulls.list("own", true).await.unwrap();
            until("the repository", || rig.calls().len() > before).await;
        }
        let asked = rig.calls().len();
        rig.answers("slow", "1");
        work.prs.schedule(vec![item]).unwrap();
        until("the refresh asked gh", || rig.calls().len() > asked).await;
        if !heads {
            work.pulls.list("own", true).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        rig.host.core.vault.lock();
        read(&work).await;
        work.close(WAIT).await;
        let started = rig.calls()[asked..].iter().any(|call| call.starts_with(waits_for));
        assert!(!started, "{waits_for}: {:?}", rig.calls());
        rig.stop().await;
    }
}
