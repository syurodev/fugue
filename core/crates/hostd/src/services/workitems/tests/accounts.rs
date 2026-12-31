//! A repository that only another account of `gh` sees (FUG-713), with a fake `gh` and made-up names.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::Clock;

use super::pulls::{head, numbers, view, AUTH, CREATE, URL_7, VIEW_7};
use super::{listed, refresh, Rig, WAIT};
use crate::services::served::until;
use crate::services::workitems::gh::{Failed, Gh, Limits};

pub(super) const LIST: &str = "auth status --hostname=github.com";
pub(super) const TOKEN: &str = "auth token --hostname=github.com --user=second-user";
/// The token of the second account of the fake `gh`, which alone sees the repository.
pub(super) const SECRET: &str = "made-up-token-of-the-second-user";

pub(super) fn account(login: &str, state: &str, active: bool) -> String {
    format!(r#"{{"state":"{state}","active":{active},"login":"{login}"}}"#)
}

pub(super) fn accounts(host: &str, others: &[&str]) -> String {
    let mut all = vec![account("first-user", "success", true)];
    all.extend(others.iter().map(|login| account(login, "success", false)));
    format!(r#"{{"hosts":{{"{host}":[{}]}}}}"#, all.join(","))
}

/// What the host gives its own runner: the vault, a clock and where accounts are kept.
pub(super) fn knows_vault(gh: &Gh, rig: &Rig, clock: Arc<dyn Clock>) {
    let core = &rig.host.core;
    gh.unlocked_by(core.vault.clone(), clock, Arc::clone(&core.transcripts), Arc::clone(&core.logger));
}

impl Rig {
    /// Two accounts are signed in; the repository is the second's alone.
    pub(super) fn private(&self) {
        self.answers("private", SECRET);
        self.answers("accounts.json", &accounts("github.com", &["second-user"]));
        self.answers("token-second-user", &format!("{SECRET}\n"));
    }

    /// Nothing `gh` was told on its command line, and nothing the host logged, holds the token.
    pub(super) fn keeps_the_token(&self) {
        let calls = self.calls();
        assert!(!calls.iter().any(|call| call.contains(SECRET) || call.contains("auth switch")), "{calls:?}");
        assert!(!self.host.log().contains(SECRET), "the token is in the log");
    }

    pub(super) fn calls_since(&self, seen: usize) -> Vec<String> {
        self.calls().split_off(seen)
    }
}

#[tokio::test]
async fn a_request_only_the_second_account_sees_is_linked_and_that_account_is_remembered() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "made by the second"));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    assert_eq!(rig.calls(), [AUTH, VIEW_7, LIST, TOKEN, VIEW_7]);
    let card = rig.card("s-1", false).await;
    assert_eq!((numbers(&card), card.pulls[0].title.as_str(), card.reader_hint.as_str()), (vec![7], "made by the second", ""));

    // The next read goes to that account at once.
    let (work, clock) = rig.service(WAIT, &[]);
    let read = |seen: usize| {
        let (work, rig) = (&work, &rig);
        async move {
            work.pulls.list("s-1", true).await.unwrap();
            super::pulls::read(work).await;
            rig.calls_since(seen)
        }
    };
    let seen = rig.calls().len();
    assert_eq!(read(seen).await, [AUTH, TOKEN, VIEW_7]);
    clock.advance(Duration::from_secs(60));
    assert_eq!(read(rig.calls().len()).await, [TOKEN, VIEW_7]);

    // A lock drops it from memory, and it is read from disk again.
    rig.host.core.vault.lock();
    rig.host.unlock(&rig.app).await;
    clock.advance(Duration::from_secs(60));
    let after = read(rig.calls().len()).await;
    assert!(after.ends_with(&[TOKEN.to_owned(), VIEW_7.to_owned()]) && !after.contains(&LIST.to_owned()), "{after:?}");
    rig.keeps_the_token();
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_remembered_account_that_no_longer_sees_it_is_forgotten() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    let (work, clock) = rig.service(WAIT, &[]);
    work.pulls.list("s-1", true).await.unwrap();
    super::pulls::read(&work).await;
    // The repository is the active account's now.
    rig.forget("private");
    rig.forget("token-second-user");
    clock.advance(Duration::from_secs(60));
    let seen = rig.calls().len();
    work.pulls.list("s-1", true).await.unwrap();
    super::pulls::read(&work).await;
    assert_eq!(rig.calls_since(seen), [TOKEN, VIEW_7]);
    clock.advance(Duration::from_secs(60));
    let seen = rig.calls().len();
    work.pulls.list("s-1", true).await.unwrap();
    super::pulls::read(&work).await;
    assert_eq!(rig.calls_since(seen), [VIEW_7]);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn when_no_account_sees_it_the_card_says_so_and_it_is_linked_once_one_does() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    // Five more that are signed in, a login gh would read as a flag, and one that is not signed in.
    let signed_out = account("u-0", "refresh_expired", false);
    let many = accounts("github.com", &["u-1", "--flag", "u-2", "u-3", "u-4", "u-5"]);
    let many = many.replacen('[', &format!("[{signed_out},"), 1);
    rig.answers("accounts.json", &many);
    for login in ["u-1", "u-2", "u-3", "u-4", "u-5"] {
        rig.answers(&format!("token-{login}"), "made-up-token-that-sees-nothing\n");
    }
    rig.answers("view-7.json", &view("OPEN", "one"));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    let tried: Vec<String> = rig.calls().into_iter().filter(|call| call.starts_with("auth token")).collect();
    let users: Vec<&str> = tried.iter().filter_map(|call| call.rsplit("--user=").next()).collect();
    assert_eq!(users, ["u-1", "u-2", "u-3", "u-4"]);
    let card = rig.card("s-1", false).await;
    assert!(card.pulls.is_empty());
    assert!(card.reader_hint.contains("gh auth login"), "{}", card.reader_hint);
    assert!(!card.reader_hint.contains("acme"));
    assert!(!rig.host.log().contains("acme/app"), "the repository's name is in the log");

    // A host that starts finds what waits, with no new call of the session and no card opened.
    let seen = rig.calls().len();
    let (work, clock) = rig.service(WAIT, &[]);
    until("what waits is asked about", || rig.calls_since(seen).iter().filter(|call| *call == VIEW_7).count() == 5).await;
    super::pulls::read(&work).await;
    assert!(!work.pulls.list("s-1", false).await.unwrap().reader_hint.is_empty());

    // The right account is signed in: the next look links it, and the card stops saying so.
    rig.answers("accounts.json", &accounts("github.com", &["second-user"]));
    clock.advance(Duration::from_secs(31));
    work.pulls.list("s-1", true).await.unwrap();
    super::pulls::read(&work).await;
    let card = work.pulls.list("s-1", false).await.unwrap();
    assert_eq!((card.pulls.len(), card.reader_hint.as_str()), (1, ""));
    rig.keeps_the_token();
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_gh_too_old_to_list_its_accounts_or_a_token_of_the_host_leaves_it_waiting() {
    for case in ["old-gh", "own token"] {
        let rig = Rig::new().await;
        rig.session("s-1").await;
        rig.private();
        // Not listed while the rig's own host looks.
        rig.forget("accounts.json");
        rig.answers("view-7.json", &view("OPEN", "one"));
        rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
        rig.answers("accounts.json", &accounts("github.com", &["second-user"]));
        let more: &[(&str, &str)] = if case == "old-gh" { &[] } else { &[("GH_TOKEN", "a-token-of-the-host")] };
        if case == "old-gh" {
            rig.answers("old-gh", "");
        }
        let seen = rig.calls().len();
        let (work, _) = rig.service(WAIT, more);
        work.pulls.list("s-1", true).await.unwrap();
        until("it was asked", || rig.calls_since(seen).iter().any(|call| call == VIEW_7)).await;
        super::pulls::read(&work).await;
        let calls = rig.calls_since(seen);
        assert!(!calls.iter().any(|call| call.starts_with("auth token")), "{case}: {calls:?}");
        let answer = work.pulls.list("s-1", false).await.unwrap();
        assert!(answer.pulls.is_empty() && !answer.reader_hint.is_empty(), "{case}");
        if case == "own token" {
            assert!(!calls.iter().any(|call| call == LIST), "{calls:?}");
            assert!(answer.reader_hint.contains("GH_TOKEN"), "{}", answer.reader_hint);
        }
        rig.keeps_the_token();
        work.close(WAIT).await;
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_lock_between_the_token_and_the_command_starts_no_command_with_it() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    rig.hold("auth-token");
    rig.commit(super::observer::tool("s-1", "a", ("Bash", "succeeded"), CREATE, URL_7)).await;
    until("the token is asked for", || rig.calls().iter().any(|call| call == TOKEN)).await;
    rig.host.core.vault.lock();
    rig.release("auth-token");
    super::pulls::read(&rig.host.work_items).await;
    until("gh to end", || rig.host.work_items.prs.gh_idle()).await;
    assert_eq!(rig.calls(), [AUTH, VIEW_7, LIST, TOKEN]);
    rig.stop().await;
}

#[tokio::test]
async fn the_branch_rule_and_the_work_items_use_the_account_that_sees_the_repository() {
    let rig = Rig::new().await;
    rig.on_branch("s-1", "feat/x").await;
    rig.private();
    rig.answers("head-feat_x.json", &format!("[{}]", head(9, "2126-01-01T00:00:00Z", false)));
    rig.answers("view-9.json", &view("OPEN", "of the branch"));
    let (work, _) = rig.service(WAIT, &[]);
    work.pulls.list("s-1", true).await.unwrap();
    super::pulls::read(&work).await;
    assert_eq!(numbers(&work.pulls.list("s-1", false).await.unwrap()), [9]);
    let calls = rig.calls();
    assert!(calls.iter().any(|call| call.contains("--author=@me")) && calls.iter().any(|call| call == TOKEN), "{calls:?}");

    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    assert_eq!(work.prs.of(&id).len(), 1);
    rig.keeps_the_token();
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn an_enterprise_host_takes_the_token_as_its_own_variable() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("accounts.json", &accounts("git.example.test", &["second-user"]));
    rig.answers("list.json", &format!("[{}]", listed(1, "main", "start")));
    let env = [("PATH".into(), rig.host.path("bin").into_os_string()), ("GH_HOST".into(), "git.example.test".into())];
    let limits = Limits { wait: WAIT, hard: WAIT, refresh: Duration::from_secs(600) };
    let gh = Gh::new(&env, rig.host.core.accounts.processes().clone(), limits);
    let until = tokio::time::Instant::now() + Duration::from_secs(600);
    // No other account before the runner knows the vault.
    assert_eq!(gh.of_repository(&rig.repo, until).await.err(), Some(Failed::NoRepository));
    knows_vault(&gh, &rig, std::sync::Arc::new(fugue_platform::clock::SystemClock));
    assert_eq!(gh.of_repository(&rig.repo, until).await.map(|prs| prs.len()), Ok(1));
    let env = std::fs::read_to_string(rig.repo.join(".fake-gh/env")).unwrap();
    assert!(env.contains(&format!("GH_ENTERPRISE_TOKEN={SECRET}")) && !env.lines().any(|line| line.starts_with("GH_TOKEN=")));
    rig.stop().await;
}

#[tokio::test]
async fn a_lock_stops_the_token_of_a_read_nothing_else_takes_back() {
    let rig = Rig::new().await;
    rig.private();
    let env = [("PATH".into(), rig.host.path("bin").into_os_string())];
    let limits = Limits { wait: WAIT, hard: WAIT, refresh: Duration::from_secs(600) };
    let gh = std::sync::Arc::new(Gh::new(&env, rig.host.core.accounts.processes().clone(), limits));
    knows_vault(&gh, &rig, std::sync::Arc::new(fugue_platform::clock::SystemClock));
    rig.hold("auth-token");
    // The list of a root, which the work items ask for whether or not the vault stays open.
    let (listing, repo) = (std::sync::Arc::clone(&gh), rig.repo.clone());
    let until_ = tokio::time::Instant::now() + Duration::from_secs(600);
    let listed = tokio::spawn(async move { listing.of_repository(&repo, until_).await.err() });
    until("the token is asked for", || rig.calls().iter().any(|call| call == TOKEN)).await;
    rig.host.core.vault.lock();
    rig.release("auth-token");
    assert_eq!(listed.await.unwrap(), Some(Failed::Withdrawn));
    assert_eq!(rig.calls().last().map(String::as_str), Some(TOKEN));
    rig.stop().await;
}
