//! The kept accounts of pull requests: what is one row, how many there are, and the vault.

use super::*;
use crate::{PullAccount, MAX_PULL_ACCOUNTS};

fn row(owner: &str, root: &str, login: &str) -> PullAccount {
    PullAccount { host: "github.com".to_owned(), owner: owner.to_owned(), root: root.to_owned(), login: login.to_owned() }
}

async fn logins(fixture: &Fixture) -> Vec<String> {
    let under = fixture.vault.snapshot();
    let mut rows = fixture.vendor.pull_accounts(&under, "github").await.unwrap();
    rows.sort_by(|a, b| (&a.owner, &a.root).cmp(&(&b.owner, &b.root)));
    rows.into_iter().map(|row| row.login).collect()
}

#[tokio::test]
async fn an_owner_is_one_row_in_any_case_and_a_root_only_as_it_is() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    let under = fixture.vault.snapshot();
    let keep = async |account| fixture.vendor.keep_pull_account(&under, "github", account).await.unwrap();
    keep(row("Acme", "", "first-user")).await;
    keep(row("acme", "", "second-user")).await;
    keep(row("", "/made/up/App", "third-user")).await;
    keep(row("", "/made/up/app", "fourth-user")).await;
    assert_eq!(logins(&fixture).await, ["third-user", "fourth-user", "second-user"]);
    let other = PullAccount { host: "GitHub.com".to_owned(), ..row("ACME", "", "fifth-user") };
    keep(other).await;
    assert_eq!(logins(&fixture).await, ["third-user", "fourth-user", "fifth-user"]);
    fixture.vendor.forget_pull_account(&under, "github", "GITHUB.com", "fifth-user").await.unwrap();
    assert_eq!(logins(&fixture).await, ["third-user", "fourth-user"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_rows_written_longest_ago_make_room() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    let under = fixture.vault.snapshot();
    for n in 0..MAX_PULL_ACCOUNTS + 2 {
        fixture.vendor.keep_pull_account(&under, "github", row(&format!("owner-{n}"), "", "second-user")).await.unwrap();
    }
    let rows = fixture.vendor.pull_accounts(&under, "github").await.unwrap();
    assert_eq!(rows.len(), MAX_PULL_ACCOUNTS);
    assert!(!rows.iter().any(|row| row.owner == "owner-0" || row.owner == "owner-1"));
    fixture.shutdown().await;
}

#[tokio::test]
async fn nothing_is_read_or_written_under_a_vault_that_has_locked() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    let under = fixture.vault.snapshot();
    fixture.vendor.keep_pull_account(&under, "github", row("acme", "", "second-user")).await.unwrap();
    fixture.vault.lock();
    assert!(fixture.vendor.pull_accounts(&under, "github").await.is_err());
    assert!(fixture.vendor.keep_pull_account(&under, "github", row("other", "", "second-user")).await.is_err());
    assert!(fixture.vendor.forget_pull_account(&under, "github", "github.com", "second-user").await.is_err());
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_login_forgotten_on_one_host_keeps_its_rows_of_another() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    let under = fixture.vault.snapshot();
    let elsewhere = PullAccount { host: "git.example.test".to_owned(), ..row("acme", "", "second-user") };
    for account in [row("acme", "", "second-user"), elsewhere.clone()] {
        fixture.vendor.keep_pull_account(&under, "github", account).await.unwrap();
    }
    fixture.vendor.forget_pull_account(&under, "github", "github.com", "second-user").await.unwrap();
    assert_eq!(fixture.vendor.pull_accounts(&under, "github").await.unwrap(), [elsewhere]);
    fixture.shutdown().await;
}
