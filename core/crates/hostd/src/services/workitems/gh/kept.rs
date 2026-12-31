//! The accounts that answered, on disk (FUG-725), so that a start or an unlock does not search
//! again. A login and whom it was asked for; a token is never written.
//!
//! The table is read once per unlock, when something is first asked, and a login read from it is
//! checked as one `gh` lists. A read or a write that fails is logged with its code alone, and the
//! search goes on without it.
//!
//! Callers: `accounts`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::Code;
use fugue_vault::{Snapshot, Vault};
use fugue_vendorstore::PullAccount;

use super::accounts::About;
use super::status::plain_login;
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::transcript::Transcripts;

const PROVIDER: &str = "github";

/// Who answered, and the unlock it was in.
pub(super) type Answered = HashMap<About, (Snapshot, String)>;

/// What the accounts are used under, and where they are kept.
pub(super) struct Held {
    pub(super) vault: Vault,
    pub(super) clock: Arc<dyn Clock>,
    transcripts: Arc<Transcripts>,
    logger: Arc<HostLogger>,
    /// The unlock the table was read in.
    read: tokio::sync::Mutex<Option<Snapshot>>,
}

/// The key of a question in memory and on disk: a host is the same in any case.
pub(super) fn key(about: &About) -> About {
    (about.0.to_ascii_lowercase(), about.1.clone())
}

fn row(about: &About, login: &str) -> PullAccount {
    let (host, value) = key(about);
    // An owner has no slash, and a root is an absolute path.
    let (owner, root) = if value.starts_with('/') { (String::new(), value) } else { (value, String::new()) };
    PullAccount { host, owner, root, login: login.to_owned() }
}

impl Held {
    pub(super) fn new(vault: Vault, clock: Arc<dyn Clock>, transcripts: Arc<Transcripts>, logger: Arc<HostLogger>) -> Self {
        Self { vault, clock, transcripts, logger, read: tokio::sync::Mutex::default() }
    }

    fn warn(&self, what: &str, code: Code) {
        self.logger.log(LogLevel::Warn, &format!("pull request accounts: {what}: {code}"));
    }

    /// Puts the kept rows into `answered`, the first time of an unlock. What memory learned in
    /// this unlock stays.
    pub(super) async fn load(&self, under: &Snapshot, answered: &Mutex<Answered>) {
        let mut read = self.read.lock().await;
        if read.as_ref() == Some(under) {
            return;
        }
        let ended = self.transcripts.records().pull_accounts(under, PROVIDER).await;
        // Marked once the read has ended, failed or not: an ask that is dropped before, for its time
        // limit, leaves the table to the next one.
        *read = Some(under.clone());
        let rows = match ended {
            Ok(rows) => rows,
            Err(err) => return self.warn("read", err.code()),
        };
        let mut answered = answered.lock().unwrap_or_else(PoisonError::into_inner);
        for row in rows.into_iter().filter(|row| plain_login(&row.login)) {
            let value = if row.owner.is_empty() { row.root } else { row.owner.to_ascii_lowercase() };
            let about = key(&(row.host, value));
            if answered.get(&about).is_none_or(|(at, _)| at != under) {
                answered.insert(about, (under.clone(), row.login));
            }
        }
    }

    pub(super) async fn keep(&self, under: &Snapshot, about: &About, login: &str) {
        let account = row(about, login);
        if let Err(err) = self.transcripts.records().keep_pull_account(under, PROVIDER, account).await {
            self.warn("write", err.code());
        }
    }

    /// Takes away what is kept of one question.
    pub(super) async fn drop_answer(&self, under: &Snapshot, about: &About) {
        if let Err(err) = self.transcripts.records().drop_pull_answer(under, PROVIDER, row(about, "")).await {
            self.warn("delete", err.code());
        }
    }

    pub(super) async fn forget(&self, under: &Snapshot, host: &str, login: &str) {
        if let Err(err) = self.transcripts.records().forget_pull_account(under, PROVIDER, host, login).await {
            self.warn("delete", err.code());
        }
    }
}
