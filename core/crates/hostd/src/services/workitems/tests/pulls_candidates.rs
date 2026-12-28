//! What a call may have created is a link only when GitHub says it was created while the call ran
//! (FUG-685).

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::FakeClock;
use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_storage::db_error;

use super::super::WorkItemHost;
use super::observer::tool;
use super::pulls::{head, numbers, read, until_decided, view, view_at, AUTH, CREATE, RAN_AT, URL_7, VIEW_7};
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
    rig.answers("view-7.json", &view_at("OPEN", "old", "2026-11-02T09:00:00Z"));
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

/// The window is the call's start and end, each widened by two minutes.
#[tokio::test]
async fn the_time_decides() {
    let rig = Rig::new().await;
    let made = [
        (1, "2026-11-02T09:57:59Z", false),
        (2, "2026-11-02T09:58:00Z", true),
        (3, "2026-11-02T10:02:00Z", true),
        (4, "2026-11-02T10:02:01Z", false),
    ];
    for (number, created, linked) in made {
        let session = format!("s-{number}");
        rig.session(&session).await;
        rig.answers(&format!("view-{number}.json"), &view_at("OPEN", "t", created));
        rig.ran(&session, "a", "succeeded", CREATE, &format!("https://github.com/acme/app/pull/{number}\n")).await;
        let card = rig.card(&session, false).await;
        assert_eq!(card.pulls.len(), usize::from(linked), "{created}");
    }
    rig.stop().await;
}

/// A session may open a request in a repository it does not work in. The name is kept as GitHub
/// spells it, and the same request in another case is the same one.
#[tokio::test]
async fn a_request_of_another_repository_is_linked_under_githubs_spelling() {
    let rig = Rig::new().await;
    let said = view("OPEN", "seven").replacen('{', r#"{"url":"https://github.com/Other/App/pull/7","#, 1);
    rig.answers("view-7.json", &said);
    rig.session("s-1").await;
    rig.ran("s-1", "a", "succeeded", CREATE, "https://github.com/other/app/pull/7\n").await;
    assert_eq!(rig.calls(), [AUTH, "pr view 7 --repo=github.com/other/app"]);
    rig.ran("s-1", "b", "succeeded", CREATE, "https://github.com/OTHER/APP/pull/7\n").await;
    let card = rig.card("s-1", false).await;
    assert_eq!(card.pulls.iter().map(|pull| (pull.repo.as_str(), pull.title.as_str())).collect::<Vec<_>>(), [("Other/App", "seven")]);
    assert_eq!(candidates(&rig, "s-1").await, 0);
    assert_eq!(rig.calls().len(), 2, "linked by the session's call already");
    rig.stop().await;
}

#[tokio::test]
async fn a_number_the_repository_does_not_have_is_dropped_at_once() {
    let rig = Rig::new().await;
    rig.answers("no-request-7", "");
    rig.session("s-1").await;
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    assert_eq!(candidates(&rig, "s-1").await, 0);
    rig.stop().await;
}

/// A call that printed a request of a repository `gh` cannot resolve, and a host of its own,
/// whose clock the test moves.
async fn unresolved(rig: &Rig) -> (WorkItemHost, Arc<FakeClock>) {
    rig.session("s-1").await;
    // As the host's own watch: the first try fails for no stated reason.
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    rig.answers("no-repository", "");
    rig.service(WAIT, &[])
}

async fn look_again(work: &WorkItemHost, clock: &FakeClock) {
    clock.advance(Duration::from_secs(30));
    work.pulls.list("s-1", true).await.unwrap();
    read(work).await;
}

const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Another account of the same user may read it: five tries within a while are not the end.
#[tokio::test]
async fn a_repository_that_does_not_resolve_is_kept_while_its_call_is_young() {
    let rig = Rig::new().await;
    let (work, clock) = unresolved(&rig).await;
    for _ in 0..10 {
        look_again(&work, &clock).await;
    }
    assert_eq!(candidates(&rig, "s-1").await, 1);
    assert!(rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count() > 5);
    clock.advance(WEEK);
    look_again(&work, &clock).await;
    assert_eq!(candidates(&rig, "s-1").await, 0);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn an_old_call_is_given_up_only_after_five_tries() {
    let rig = Rig::new().await;
    let (work, clock) = unresolved(&rig).await;
    clock.advance(WEEK);
    for _ in 0..10 {
        look_again(&work, &clock).await;
    }
    assert_eq!(candidates(&rig, "s-1").await, 0);
    let views = rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count();
    assert_eq!(views, 1 + 5, "the first, which was not counted, and five tries");
    work.close(WAIT).await;
    rig.stop().await;
}

/// What was asked about stands behind what never was, so that it does not hold the places of an
/// unlock.
#[tokio::test]
async fn a_stuck_candidate_stands_behind_those_never_asked_about() {
    let rig = Rig::new().await;
    let records = rig.host.core.transcripts.records();
    for session in ["old", "new"] {
        rig.session(session).await;
        let pulls = vec![("acme/app".to_owned(), 7), ("acme/app".to_owned(), 8)];
        records.add_candidates(&rig.host.core.vault.snapshot(), session, pulls, RAN_AT.to_owned(), RAN_AT.to_owned()).await.unwrap();
    }
    assert_eq!(records.candidate_sessions(2).await.unwrap(), ["new", "old"]);
    records.tried(&rig.host.core.vault.snapshot(), "new", "acme/app", 7, false, false).await.unwrap();
    assert_eq!(records.candidates("new").await.unwrap().iter().map(|call| call.number).collect::<Vec<_>>(), [8, 7]);
    records.tried(&rig.host.core.vault.snapshot(), "new", "acme/app", 8, false, false).await.unwrap();
    assert_eq!(records.candidate_sessions(2).await.unwrap(), ["old", "new"]);
    records.tried(&rig.host.core.vault.snapshot(), "old", "ACME/app", 7, false, false).await.unwrap();
    records.tried(&rig.host.core.vault.snapshot(), "old", "acme/app", 8, false, false).await.unwrap();
    assert_eq!(records.candidate_sessions(2).await.unwrap(), ["new", "old"]);
    // Five times unresolved, and not old: last, though the other was asked about since.
    for _ in 0..5 {
        records.tried(&rig.host.core.vault.snapshot(), "new", "acme/app", 7, true, false).await.unwrap();
    }
    records.tried(&rig.host.core.vault.snapshot(), "old", "acme/app", 7, false, false).await.unwrap();
    records.tried(&rig.host.core.vault.snapshot(), "old", "acme/app", 8, false, false).await.unwrap();
    records.tried(&rig.host.core.vault.snapshot(), "new", "acme/app", 8, false, false).await.unwrap();
    assert_eq!(records.candidates("new").await.unwrap().iter().map(|call| call.number).collect::<Vec<_>>(), [8, 7]);
    for _ in 0..5 {
        records.tried(&rig.host.core.vault.snapshot(), "new", "acme/app", 8, true, false).await.unwrap();
    }
    assert_eq!(records.candidate_sessions(2).await.unwrap(), ["old", "new"]);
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
    let mut events = rig.host.core.hub.subscribe("vendor-sessions", None).await.unwrap();
    events.take_snapshot().unwrap();
    rig.ran("first", "a", "succeeded", CREATE, URL_7).await;
    until_decided(&rig).await;
    let told = async {
        loop {
            let event = events.next().await.unwrap();
            let payload = String::from_utf8(event.payload.to_vec()).unwrap();
            if event.kind == "vendor_session.pulls_changed" && payload.contains("\"second\"") {
                break;
            }
        }
    };
    // Times out unless the session is told that its link is gone.
    tokio::time::timeout(Duration::from_secs(10), told).await.unwrap();
    assert!(rig.card("second", false).await.pulls.is_empty());
    assert_eq!(numbers(&rig.card("first", false).await), [7]);
    rig.stop().await;
}

/// A repository name that holds a protected value is not written while it waits either.
#[tokio::test]
async fn a_masked_name_never_reaches_the_candidates() {
    let rig = Rig::new().await;
    let secret = "hunter2-secret-value";
    let put = secretspb::PutSecretRequest {
        command_id: "p1".to_owned(),
        scope_kind: secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
        name: "token".to_owned(),
        value: secret.as_bytes().to_vec(),
        ..Default::default()
    };
    rig.app.put_secret(put).await.unwrap();
    // Signed out: nothing is decided, so what was noted stays to be seen.
    rig.answers("logged-out", "");
    rig.session("s-1").await;
    rig.ran("s-1", "a", "succeeded", CREATE, &format!("https://github.com/acme/{secret}/pull/1\n{URL_7}")).await;
    let noted = rig.host.core.transcripts.records().candidates("s-1").await.unwrap();
    assert_eq!(noted.iter().map(|call| call.repo.as_str()).collect::<Vec<_>>(), ["acme/app"]);
    rig.stop().await;
}
