//! Which account of a code host sees the pull requests of an owner or of a root (FUG-725): a
//! login, never a token. The host asks and checks what it reads; the provider is the caller's.
//!
//! Nothing is read or written under a vault state other than the one the caller names.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{self, params, TransactionBehavior};
use fugue_vault::Snapshot;

use crate::commit::commit_under;
use crate::error::sql;
use crate::payload;
use crate::store::VendorStore;

/// The most rows that are kept: the ones written longest ago go first.
pub const MAX_PULL_ACCOUNTS: usize = 1024;

/// The account that answered for an owner, or for a root when `owner` is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullAccount {
    pub host: String,
    pub owner: String,
    pub root: String,
    pub login: String,
}

impl VendorStore {
    /// The rows of `provider`.
    pub async fn pull_accounts(&self, under: &Snapshot, provider: &'static str) -> Result<Vec<PullAccount>, Error> {
        let under = under.clone();
        self.run(move |conn, context| {
            let failed = sql("read the accounts of the pull requests");
            let read = || {
                let mut statement =
                    conn.prepare("SELECT host,owner,root,login FROM vendor_pull_accounts WHERE provider=?1").map_err(&failed)?;
                let rows = statement
                    .query_map([provider], |row| {
                        Ok(PullAccount { host: row.get(0)?, owner: row.get(1)?, root: row.get(2)?, login: row.get(3)? })
                    })
                    .map_err(&failed)?;
                rows.collect::<Result<Vec<_>, rusqlite::Error>>().map_err(&failed)
            };
            context.vault.with_unlocked(&under, read).map_err(payload::vault_failure)
        })
        .await
    }

    /// Writes `account`; a row that already says it is left as it is.
    pub async fn keep_pull_account(&self, under: &Snapshot, provider: &'static str, account: PullAccount) -> Result<(), Error> {
        let under = under.clone();
        self.run(move |conn, context| {
            let failed = sql("keep the account of the pull requests");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            let PullAccount { host, owner, root, login } = account;
            tx.execute(
                "DELETE FROM vendor_pull_accounts WHERE provider=?1 AND host=?2 AND owner=?3 AND root=?4 AND login<>?5",
                params![provider, host, owner, root, login],
            )
            .map_err(&failed)?;
            tx.execute(
                "INSERT INTO vendor_pull_accounts(provider,host,owner,root,login,answered_at) VALUES (?1,?2,?3,?4,?5,?6)
                 ON CONFLICT DO NOTHING",
                params![provider, host, owner, root, login, context.now()],
            )
            .map_err(&failed)?;
            tx.execute(
                "DELETE FROM vendor_pull_accounts WHERE rowid IN (SELECT rowid FROM vendor_pull_accounts
                 ORDER BY rowid DESC LIMIT -1 OFFSET ?1)",
                [MAX_PULL_ACCOUNTS as i64],
            )
            .map_err(&failed)?;
            commit_under(context, &under, tx, "keep the account of the pull requests")
        })
        .await
    }

    /// Takes away the row of what `asked` names; its login is not looked at.
    pub async fn drop_pull_answer(&self, under: &Snapshot, provider: &'static str, asked: PullAccount) -> Result<(), Error> {
        let under = under.clone();
        self.run(move |conn, context| {
            let failed = sql("drop the account of the pull requests");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            tx.execute(
                "DELETE FROM vendor_pull_accounts WHERE provider=?1 AND host=?2 AND owner=?3 AND root=?4",
                params![provider, asked.host, asked.owner, asked.root],
            )
            .map_err(&failed)?;
            commit_under(context, &under, tx, "drop the account of the pull requests")
        })
        .await
    }

    /// Takes away every row of `login` on `host`.
    pub async fn forget_pull_account(&self, under: &Snapshot, provider: &'static str, host: &str, login: &str) -> Result<(), Error> {
        let (under, host, login) = (under.clone(), host.to_owned(), login.to_owned());
        self.run(move |conn, context| {
            let failed = sql("forget the account of the pull requests");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            tx.execute("DELETE FROM vendor_pull_accounts WHERE provider=?1 AND host=?2 AND login=?3", params![provider, host, login])
                .map_err(&failed)?;
            commit_under(context, &under, tx, "forget the account of the pull requests")
        })
        .await
    }
}
