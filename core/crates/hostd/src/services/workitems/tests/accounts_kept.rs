//! Who answered is kept on disk (FUG-725), with a fake `gh` and made-up names.

use std::fs;
use std::path::Path;

use fugue_vendorstore::PullAccount;

use super::accounts::{accounts, LIST, SECRET, TOKEN};
use super::accounts_review::{later, runner, NOTHING};
use super::pulls::view;
use super::Rig;
use crate::services::workitems::gh::{Failed, Gh, ALWAYS};

const THIRD: &str = "auth token --hostname=github.com --user=third-user";

/// The calls of one question about the root, which must be answered.
async fn asked(rig: &Rig, gh: &Gh) -> Vec<String> {
    let seen = rig.calls().len();
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_ok());
    rig.calls_since(seen)
}

/// The calls of one question about a request of `acme`.
async fn viewed(rig: &Rig, gh: &Gh) -> Vec<String> {
    let seen = rig.calls().len();
    assert!(gh.view(&rig.repo, "Acme/app", 7, later(), ALWAYS).await.is_ok());
    rig.calls_since(seen)
}

async fn kept(rig: &Rig) -> Vec<String> {
    let under = rig.host.core.vault.snapshot();
    let rows = rig.host.core.transcripts.records().pull_accounts(&under, "github").await.unwrap();
    rows.into_iter().map(|row| row.login).collect()
}

async fn keeps(rig: &Rig, owner: &str, root: &str, login: &str) {
    let under = rig.host.core.vault.snapshot();
    let row = PullAccount { host: "GitHub.com".to_owned(), owner: owner.to_owned(), root: root.to_owned(), login: login.to_owned() };
    rig.host.core.transcripts.records().keep_pull_account(&under, "github", row).await.unwrap();
}

/// Every byte under `dir`.
fn bytes(dir: &Path, into: &mut Vec<u8>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            bytes(&path, into);
        } else if path.is_file() {
            into.extend(fs::read(path).unwrap());
        }
    }
}

#[tokio::test]
async fn a_new_start_or_an_unlock_asks_the_kept_account_at_once() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    let first = runner(&rig, &[]);
    assert_eq!(asked(&rig, &first).await, ["repo view", LIST, TOKEN, "repo view"]);
    let of_owner = viewed(&rig, &first).await;
    assert!(of_owner.contains(&LIST.to_owned()), "{of_owner:?}");

    let restarted = runner(&rig, &[]);
    assert_eq!(asked(&rig, &restarted).await, [TOKEN, "repo view"]);
    assert_eq!(viewed(&rig, &restarted).await.first().map(String::as_str), Some(TOKEN));

    rig.host.core.vault.lock();
    rig.host.unlock(&rig.app).await;
    assert_eq!(asked(&rig, &restarted).await, [TOKEN, "repo view"]);

    // The token is in no file of the host, and the kept rows are there to be found in them.
    let mut held = Vec::new();
    bytes(&rig.host.path("data"), &mut held);
    let found = |what: &str| held.windows(what.len()).any(|window| window == what.as_bytes());
    assert!(found("second-user") && !found(SECRET));
    rig.keeps_the_token();
    rig.stop().await;
}

#[tokio::test]
async fn a_kept_login_that_is_not_one_is_never_an_argument() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    let long = "x".repeat(40);
    for login in ["--web", "with space", &long] {
        keeps(&rig, "acme", "", login).await;
        let calls = viewed(&rig, &runner(&rig, &[])).await;
        assert!(calls[0].starts_with("pr view") && !calls.iter().any(|call| call.contains(login)), "{calls:?}");
    }
    rig.stop().await;
}

#[tokio::test]
async fn an_owner_is_read_in_any_case_and_the_table_once_an_unlock() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    keeps(&rig, "ACME", "", "second-user").await;
    let gh = runner(&rig, &[]);
    assert_eq!(viewed(&rig, &gh).await.first().map(String::as_str), Some(TOKEN));
    // What appears on disk after the read is not looked for.
    keeps(&rig, "", &rig.repo.to_string_lossy(), "second-user").await;
    assert_eq!(asked(&rig, &gh).await, ["repo view", LIST, TOKEN, "repo view"]);
    rig.stop().await;
}

#[tokio::test]
async fn a_locked_vault_or_a_token_of_the_host_uses_no_kept_account() {
    let rig = Rig::new().await;
    rig.private();
    keeps(&rig, "", &rig.repo.to_string_lossy(), "second-user").await;
    let own = runner(&rig, &[("GH_TOKEN", SECRET)]);
    assert_eq!(asked(&rig, &own).await, ["repo view"]);
    rig.host.core.vault.lock();
    let gh = runner(&rig, &[]);
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_err());
    assert_eq!(rig.calls().last().map(String::as_str), Some("repo view"));
    assert!(!rig.calls().iter().any(|call| call == TOKEN));
    rig.stop().await;
}

#[tokio::test]
async fn an_account_that_signed_out_loses_its_rows_and_the_search_runs() {
    let rig = Rig::new().await;
    rig.private();
    asked(&rig, &runner(&rig, &[])).await;
    assert_eq!(kept(&rig).await, ["second-user"]);
    rig.forget("token-second-user");
    let gh = runner(&rig, &[]);
    let seen = rig.calls().len();
    assert!(gh.default_branch(&rig.repo, later(), ALWAYS).await.is_err());
    assert_eq!(rig.calls_since(seen), [TOKEN, "repo view", LIST]);
    assert!(kept(&rig).await.is_empty());
    rig.stop().await;
}

#[tokio::test]
async fn another_account_that_answers_takes_the_row() {
    let rig = Rig::new().await;
    rig.private();
    asked(&rig, &runner(&rig, &[])).await;
    rig.answers("token-second-user", NOTHING);
    rig.answers("token-third-user", &format!("{SECRET}\n"));
    rig.answers("accounts.json", &accounts("github.com", &["second-user", "third-user"]));
    assert_eq!(asked(&rig, &runner(&rig, &[])).await, [TOKEN, "repo view", "repo view", LIST, THIRD, "repo view"]);
    assert_eq!(kept(&rig).await, ["third-user"]);
    rig.stop().await;
}

#[tokio::test]
async fn a_table_that_cannot_be_read_or_written_leaves_the_search_as_it_was() {
    let rig = Rig::new().await;
    rig.private();
    let dropped = rig.host.core.store.call(|conn| {
        conn.execute_batch("DROP TABLE vendor_pull_accounts").unwrap();
        Ok(())
    });
    dropped.await.unwrap();
    assert_eq!(asked(&rig, &runner(&rig, &[])).await, ["repo view", LIST, TOKEN, "repo view"]);
    let log = rig.host.log();
    assert!(log.contains("pull request accounts: read") && log.contains("pull request accounts: write"), "{log}");
    assert!(!log.contains("second-user") && !log.contains("acme"), "{log}");
    rig.stop().await;
}

#[tokio::test]
async fn an_ask_that_is_dropped_while_the_table_is_read_leaves_it_to_the_next() {
    let rig = Rig::new().await;
    rig.private();
    keeps(&rig, "", &rig.repo.to_string_lossy(), "second-user").await;
    let gh = runner(&rig, &[]);
    {
        // The storage thread is held, so the read cannot end before the ask is dropped.
        let (release, held) = std::sync::mpsc::channel::<()>();
        let mut busy = std::pin::pin!(rig.host.core.store.call(move |_| {
            let _ = held.recv();
            Ok(())
        }));
        assert!(futures::poll!(busy.as_mut()).is_pending());
        {
            let mut ask = std::pin::pin!(gh.default_branch(&rig.repo, later(), ALWAYS));
            assert!(futures::poll!(ask.as_mut()).is_pending());
        }
        drop(release);
        busy.await.unwrap();
    }
    assert_eq!(asked(&rig, &gh).await, [TOKEN, "repo view"]);
    rig.stop().await;
}

#[tokio::test]
async fn a_kept_account_that_fails_gives_way_to_an_active_one_that_sees() {
    let rig = Rig::new().await;
    rig.private();
    let gh = runner(&rig, &[]);
    asked(&rig, &gh).await;
    rig.answers("forbidden", "");

    // The active one cannot see it either: the kept one's error stands, and its row.
    let seen = rig.calls().len();
    let failed = gh.default_branch(&rig.repo, later(), ALWAYS).await.err();
    assert_eq!(failed, Some(Failed::Unavailable));
    assert_eq!(rig.calls_since(seen), [TOKEN, "repo view", "repo view"]);
    assert_eq!(kept(&rig).await, ["second-user"]);

    rig.forget("private");
    assert_eq!(asked(&rig, &gh).await, [TOKEN, "repo view", "repo view"]);
    assert!(kept(&rig).await.is_empty());
    assert_eq!(asked(&rig, &gh).await, ["repo view"]);
    rig.stop().await;
}

#[tokio::test]
async fn a_root_the_kept_account_lost_loses_its_row_and_an_owner_keeps_its_own() {
    let rig = Rig::new().await;
    rig.private();
    rig.answers("view-7.json", &view("OPEN", "one"));
    let gh = runner(&rig, &[]);
    asked(&rig, &gh).await;
    viewed(&rig, &gh).await;
    rig.forget("private");
    rig.answers("lost", "");

    assert_eq!(asked(&rig, &gh).await, [TOKEN, "repo view", "repo view"]);
    assert_eq!(asked(&rig, &gh).await, ["repo view"]);
    for _ in 0..2 {
        assert_eq!(viewed(&rig, &gh).await.first().map(String::as_str), Some(TOKEN));
    }
    assert_eq!(kept(&rig).await, ["second-user"]);
    rig.stop().await;
}
