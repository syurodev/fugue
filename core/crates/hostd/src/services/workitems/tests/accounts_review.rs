//! What the review of FUG-713 found, with a fake `gh` and made-up names.

use std::fs;
use std::time::Duration;

use fugue_platform::clock::SystemClock;

use super::accounts::{account, accounts, knows_vault, LIST, SECRET, TOKEN};
use super::pulls::{head, numbers, view, view_at, AUTH, CREATE, URL_7, VIEW_7};
use super::{Rig, WAIT};
use crate::services::workitems::gh::{Gh, Limits, ALWAYS};
use crate::services::workitems::WorkItemHost;

const VIEW_8: &str = "pr view 8 --repo=github.com/acme/gone";
pub(super) const NOTHING: &str = "made-up-token-that-sees-nothing\n";
const MINUTE: Duration = Duration::from_secs(60);

/// The calls of one more look at the session's card.
async fn look(rig: &Rig, work: &WorkItemHost) -> Vec<String> {
    let seen = rig.calls().len();
    work.pulls.list("s-1", true).await.unwrap();
    super::pulls::read(work).await;
    rig.calls_since(seen)
}

/// A runner of its own, which knows the vault.
pub(super) fn runner(rig: &Rig, more: &[(&str, &str)]) -> Gh {
    let mut env = vec![("PATH".into(), rig.host.path("bin").into_os_string())];
    env.extend(more.iter().map(|(name, value)| (name.into(), value.into())));
    let limits = Limits { wait: WAIT, hard: WAIT, refresh: Duration::from_secs(600) };
    let gh = Gh::new(&env, rig.host.core.accounts.processes().clone(), limits);
    knows_vault(&gh, rig, std::sync::Arc::new(SystemClock));
    gh
}

pub(super) fn later() -> tokio::time::Instant {
    tokio::time::Instant::now() + Duration::from_secs(600)
}

/// A session with one request that only the second account sees, linked.
async fn linked() -> Rig {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    rig
}

#[tokio::test]
async fn the_gh_with_the_token_is_told_its_host_and_takes_no_other() {
    let rig = linked().await;
    let env = fs::read_to_string(rig.repo.join(".fake-gh/env")).unwrap();
    assert!(env.lines().any(|line| line == "GH_HOST=github.com") && env.contains(&format!("GH_TOKEN={SECRET}")), "{env}");
    rig.stop().await;

    // A directory of another host: `gh` refuses it for that `GH_HOST`, and no further account is tried.
    let rig = Rig::new().await;
    rig.private();
    rig.answers("accounts.json", &accounts("github.com", &["second-user", "third-user"]));
    rig.answers("other-host", "");
    let gh = runner(&rig, &[]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_err());
    assert_eq!(rig.calls(), ["repo view", LIST, TOKEN, "repo view"]);
    rig.stop().await;
}

#[tokio::test]
async fn a_passing_failure_of_the_remembered_account_keeps_it() {
    let rig = linked().await;
    let (work, clock) = rig.service(WAIT, &[]);
    look(&rig, &work).await;
    rig.forget("view-7.json");
    clock.advance(MINUTE);
    // The active one is asked too, and cannot see it either.
    assert_eq!(look(&rig, &work).await, [TOKEN, VIEW_7, VIEW_7]);
    assert_eq!(work.pulls.list("s-1", false).await.unwrap().reader_hint, "");
    rig.answers("view-7.json", &view("OPEN", "again"));
    clock.advance(MINUTE);
    assert_eq!(look(&rig, &work).await, [TOKEN, VIEW_7]);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_repository_no_account_sees_is_scanned_for_less_and_less_often() {
    let rig = linked().await;
    rig.answers("token-second-user", NOTHING);
    let (work, clock) = rig.service(WAIT, &[]);
    // The sign-in is asked about too, now and then.
    let asked = |calls: Vec<String>| calls.into_iter().filter(|call| call != AUTH).collect::<Vec<_>>();
    // The account kept from the link is asked first, and no other is left to try.
    let scan = [TOKEN, VIEW_7, VIEW_7, LIST];
    assert_eq!(asked(look(&rig, &work).await), scan);
    clock.advance(MINUTE);
    assert_eq!(asked(look(&rig, &work).await), scan, "30 s on");
    clock.advance(MINUTE);
    assert_eq!(asked(look(&rig, &work).await), [VIEW_7], "the next wait is 2 minutes");
    clock.advance(MINUTE);
    assert_eq!(asked(look(&rig, &work).await), scan);
    for waited in ["5 minutes", "and no longer"] {
        clock.advance(4 * MINUTE);
        assert_eq!(asked(look(&rig, &work).await), [VIEW_7], "{waited}");
        clock.advance(MINUTE);
        assert_eq!(asked(look(&rig, &work).await), scan, "{waited}");
    }
    // A lock ends the wait.
    rig.host.core.vault.lock();
    rig.host.unlock(&rig.app).await;
    clock.advance(MINUTE);
    assert!(look(&rig, &work).await.iter().any(|call| call == LIST));
    // A sign-in change does too.
    rig.answers("logged-out", "");
    clock.advance(10 * MINUTE);
    look(&rig, &work).await;
    rig.forget("logged-out");
    clock.advance(10 * MINUTE);
    look(&rig, &work).await;
    clock.advance(MINUTE);
    assert!(look(&rig, &work).await.iter().any(|call| call == LIST));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn one_missing_repository_of_an_owner_does_not_lose_the_account_of_the_others() {
    let rig = linked().await;
    let (work, clock) = rig.service(WAIT, &[]);
    look(&rig, &work).await;
    rig.answers("missing-8", "");
    rig.ran("s-1", "b", "succeeded", CREATE, "https://github.com/acme/gone/pull/8\n").await;
    clock.advance(MINUTE);
    let calls = look(&rig, &work).await;
    assert!(calls.iter().any(|call| call == VIEW_8), "{calls:?}");
    // The one list is for the missing repository; the other is asked about as that account at once.
    assert_eq!(calls.iter().filter(|call| *call == LIST).count(), 1, "{calls:?}");
    assert!(calls.ends_with(&[TOKEN.to_owned(), VIEW_7.to_owned()]), "{calls:?}");
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn an_answer_too_large_means_the_account_sees_it() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("accounts.json", &accounts("github.com", &["second-user", "third-user"]));
    rig.answers("huge-view", "");
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    assert_eq!(rig.calls(), [AUTH, VIEW_7, LIST, TOKEN, VIEW_7]);
    // And it is the one asked at once from then on.
    let (work, _) = rig.service(WAIT, &[]);
    let calls = look(&rig, &work).await;
    assert!(!calls.iter().any(|call| call.contains("third-user")), "{calls:?}");
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn the_branch_rule_asks_as_the_active_account_first_whatever_answered_before() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("head-feat_x.json", &format!("[{}]", head(9, "2126-01-01T00:00:00Z", false)));
    let gh = runner(&rig, &[]);
    assert_eq!(gh.heads(&rig.repo, "feat/x", later(), ALWAYS).await.map(|heads| heads.len()).ok(), Some(1));
    // The active account sees the repository now: its requests are the ones of `@me`.
    rig.forget("private");
    let seen = rig.calls().len();
    assert!(gh.heads(&rig.repo, "feat/x", later(), ALWAYS).await.is_ok());
    let calls = rig.calls_since(seen);
    assert!(calls.len() == 1 && calls[0].starts_with("pr list"), "{calls:?}");
    rig.stop().await;
}

#[tokio::test]
async fn no_command_takes_a_login_or_a_token_that_is_not_one() {
    let rig = Rig::new().await;
    rig.private();
    let long = "x".repeat(40);
    rig.answers("accounts.json", &accounts("github.com", &["bad.login", "with space", &long, "second-user"]));
    rig.answers("token-second-user", "made up\n");
    let gh = runner(&rig, &[]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_err());
    // Only the one login is asked for, and what it printed goes into no command.
    assert_eq!(rig.calls(), ["repo view", LIST, TOKEN]);
    rig.stop().await;
}

#[tokio::test]
async fn a_token_in_the_hosts_environment_is_named_and_reaches_gh() {
    for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
        let rig = Rig::new().await;
        let gh = runner(&rig, &[(name, "made-up-own-token")]);
        assert!(gh.unseen_hint().contains(&format!("without {name}.")), "{}", gh.unseen_hint());
        rig.stop().await;
    }
    let rig = Rig::new().await;
    let gh = runner(&rig, &[("GITHUB_ENTERPRISE_TOKEN", "made-up-own-token")]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    let env = fs::read_to_string(rig.repo.join(".fake-gh/env")).unwrap();
    assert!(env.contains("GITHUB_ENTERPRISE_TOKEN=made-up-own-token"), "{env}");
    rig.stop().await;
}

#[tokio::test]
async fn an_enterprise_cloud_host_is_known_in_any_case() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("accounts.json", &accounts("Acme.GHE.com", &["second-user"]));
    let gh = runner(&rig, &[("GH_HOST", "Acme.GHE.com")]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    let env = fs::read_to_string(rig.repo.join(".fake-gh/env")).unwrap();
    assert!(env.lines().any(|line| line == format!("GH_TOKEN={SECRET}")), "{env}");
    rig.stop().await;
}

#[tokio::test]
async fn a_gh_too_old_to_list_its_accounts_is_said_to_be_that() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("old-gh", "");
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    let hint = rig.card("s-1", false).await.reader_hint;
    assert!(hint.contains("too old"), "{hint}");
    rig.stop().await;
}

#[tokio::test]
async fn a_list_of_accounts_that_failed_says_nothing_of_the_repository() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("list-broken", "");
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    assert_eq!(rig.card("s-1", false).await.reader_hint, "");
    rig.stop().await;
}

#[tokio::test]
async fn the_hint_goes_when_the_candidate_is_given_up() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("token-second-user", NOTHING);
    rig.answers("view-7.json", &view_at("OPEN", "one", "2026-11-02T10:00:00Z"));
    let (work, clock) = rig.service(WAIT, &[]);
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    look(&rig, &work).await;
    assert_ne!(work.pulls.list("s-1", false).await.unwrap().reader_hint, "");
    clock.advance(Duration::from_secs(400 * 24 * 60 * 60));
    for _ in 0..6 {
        clock.advance(MINUTE);
        look(&rig, &work).await;
    }
    assert_eq!(work.pulls.list("s-1", false).await.unwrap().reader_hint, "");
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn an_account_that_could_not_be_checked_leaves_no_wait_behind() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    let listed = accounts("github.com", &["second-user"]);
    let second = account("second-user", "success", false);
    rig.answers("accounts.json", &listed.replace(&second, &account("second-user", "timeout", false)));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    let (work, clock) = rig.service(WAIT, &[]);
    clock.advance(MINUTE);
    assert!(look(&rig, &work).await.iter().any(|call| call == LIST));
    let card = work.pulls.list("s-1", false).await.unwrap();
    assert!(card.pulls.is_empty() && card.reader_hint.is_empty(), "{}", card.reader_hint);
    rig.answers("accounts.json", &listed);
    clock.advance(MINUTE);
    look(&rig, &work).await;
    assert_eq!(numbers(&work.pulls.list("s-1", false).await.unwrap()), [7]);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn an_account_whose_token_github_refuses_is_forgotten() {
    let rig = Rig::new().await;
    rig.private();
    let gh = runner(&rig, &[]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    rig.answers("revoked", "");
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_err());
    rig.forget("revoked");
    gh.forget_unseen();
    let seen = rig.calls().len();
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    assert_eq!(rig.calls_since(seen), ["repo view", LIST, TOKEN, "repo view"]);
    rig.stop().await;
}

#[tokio::test]
async fn an_unlock_starts_the_count_of_failed_scans_again() {
    let rig = linked().await;
    rig.answers("token-second-user", NOTHING);
    let (work, clock) = rig.service(WAIT, &[]);
    for _ in 0..2 {
        assert!(look(&rig, &work).await.iter().any(|call| call == LIST));
        clock.advance(MINUTE);
    }
    rig.host.core.vault.lock();
    rig.host.unlock(&rig.app).await;
    // The first wait is 30 seconds again.
    for _ in 0..2 {
        clock.advance(MINUTE);
        assert!(look(&rig, &work).await.iter().any(|call| call == LIST));
    }
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn an_answer_of_the_active_account_ends_the_wait() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("token-second-user", NOTHING);
    let gh = runner(&rig, &[]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_err());
    rig.forget("private");
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    rig.private();
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    rig.stop().await;
}

#[tokio::test]
async fn a_remembered_account_of_a_host_the_directory_left_gives_way_to_the_active_one() {
    let rig = Rig::new().await;
    rig.private();
    let gh = runner(&rig, &[]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    rig.forget("private");
    rig.answers("other-host", "");
    let seen = rig.calls().len();
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    assert_eq!(rig.calls_since(seen), [TOKEN, "repo view", "repo view"]);
    rig.stop().await;
}
