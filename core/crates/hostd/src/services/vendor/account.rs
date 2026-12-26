//! The account a vendor process of this host runs on: the home its CLI is given, and what is
//! checked before it starts. A session keeps the account it was created on, and no path takes
//! another one for it. The port of `syncConfiguredAccounts` and `applyAccountHome`.
//!
//! No credential is read, copied or written here. The sign-in is the vendor CLI's own, kept by it
//! in the account's home, and only its status command is asked about it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{default_primary_home, prepare_extra_home, AccountHome, CheckOutcome, LoginState, DEFAULT_ACCOUNT_ID};
use fugue_vendorstore::Session as Record;
use futures::future::BoxFuture;
use tokio_util::sync::CancellationToken;

use super::failure::{self, public, unread, Failed};
use super::start::CLAUDE;
use super::{Unread, VendorSessions};
use crate::config::LogLevel;

/// A status command that stalls tells nothing.
const CHECK_LIMIT: Duration = Duration::from_secs(10);
/// How long the making of one home may take, and of all of them at the start of the host.
const HOME_LIMIT: Duration = Duration::from_secs(10);
/// The most extra accounts taken from the configuration.
const MAX_EXTRA: usize = 64;

/// The accounts the host configuration opts into.
#[derive(Debug, Clone, Default)]
pub(crate) struct Configured {
    /// Several accounts were opted into and the vendors' terms accepted.
    pub(crate) enabled: bool,
    /// The extra accounts of Claude.
    pub(crate) claude: Vec<String>,
}

impl Configured {
    /// The extra accounts that count: none without both opt-ins.
    fn extra(&self) -> impl Iterator<Item = &str> {
        self.claude.iter().take(if self.enabled { MAX_EXTRA } else { 0 }).map(String::as_str)
    }

    fn names(&self, account: &str) -> bool {
        self.extra().any(|extra| extra == account)
    }

    /// Whether another account, configured or already set up, differs from `account` in letter
    /// case only: a file system that ignores case gives both one home, and so one sign-in.
    fn shares_a_home(&self, account: &str, set_up: &[String]) -> bool {
        let others = self.extra().chain(set_up.iter().map(String::as_str));
        others.into_iter().any(|other| other != account && other.eq_ignore_ascii_case(account))
    }
}

pub(crate) trait AccountSettings: Send + Sync {
    /// The settings as the host configuration states them now.
    fn configured(self: Arc<Self>) -> BoxFuture<'static, Result<Configured, Unread>>;
}

/// What the accounts of the host are made from.
#[derive(Clone)]
pub(crate) struct Homes {
    settings: Arc<dyn AccountSettings>,
    data_dir: PathBuf,
    /// Where the vendors' own homes are, whose settings an extra account links.
    user_home: Option<PathBuf>,
    /// One home is made at a time.
    making: Arc<Mutex<()>>,
    /// The accounts already reported as unusable, so that each is told of once.
    broken: Arc<Mutex<HashSet<String>>>,
}

impl Homes {
    pub(crate) fn new(settings: Arc<dyn AccountSettings>, data_dir: PathBuf, user_home: Option<PathBuf>) -> Self {
        Self { settings, data_dir, user_home, making: Arc::default(), broken: Arc::default() }
    }

    /// Keeps every home from being made until the returned sender is dropped.
    #[cfg(test)]
    pub(super) fn hold(&self) -> std::sync::mpsc::Sender<()> {
        let (making, (release, released), (took, held)) =
            (Arc::clone(&self.making), std::sync::mpsc::channel::<()>(), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            let _one = making.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = took.send(());
            let _ = released.recv();
        });
        let _ = held.recv();
        release
    }

    /// Makes `<data>/vendor-homes/claude/<account>`, or says that what stands there is no home: a
    /// link or a file on the way. It blocks on a task of its own.
    async fn make(&self, account: String) -> Result<AccountHome, Code> {
        let homes = self.clone();
        let made = tokio::task::spawn_blocking(move || {
            let _one = homes.making.lock().unwrap_or_else(PoisonError::into_inner);
            let primary = homes.user_home.as_deref().and_then(|home| default_primary_home(home, CLAUDE));
            prepare_extra_home(&homes.data_dir, CLAUDE, &account, primary.as_deref())
        });
        match tokio::time::timeout(HOME_LIMIT, made).await {
            Ok(Ok(home)) => home.map_err(|err| err.code()),
            Ok(Err(_)) => Err(Code::Internal),
            Err(_) => Err(Code::DeadlineExceeded),
        }
    }
}

/// Why an account may not be used.
pub(super) enum Unusable {
    /// Not in the configuration, or not one of this vendor.
    Unknown,
    /// Its home would be another account's too.
    Shared,
    /// Its home cannot be made, or is not what a home has to be.
    Home,
    /// The host configuration could not be read.
    Unread(Unread),
}

/// What the CLI of an extra account says of its sign-in.
enum SignIn {
    Own,
    /// A key or a helper signs it in, or the CLI does not say what does.
    Borrowed,
    Out,
    Unknown,
}

/// A refusal before anything started: the same command may be tried again.
fn held(message: &'static str) -> Failed {
    Failed::unsent(Code::VendorSessionState, message)
}

impl Unusable {
    /// What a start or a resume is told.
    fn starting(self) -> Failed {
        match self {
            Self::Unknown => held(failure::ACCOUNT_NOT_CONFIGURED),
            Self::Shared => held(failure::ACCOUNT_CASE),
            Self::Home => held(failure::ACCOUNT_HOME),
            Self::Unread(err) => unread(&err).untouched(),
        }
    }

    /// What a call that names an account is told.
    pub(super) fn named(self) -> Failed {
        match self {
            Self::Unknown => Failed::new(Code::NotFound, "the vendor account is not registered"),
            Self::Shared => Failed::new(Code::FailedPrecondition, "extra accounts that differ only in letter case cannot be used"),
            Self::Home => Failed::new(Code::FailedPrecondition, "the vendor account cannot be used"),
            Self::Unread(err) => unread(&err),
        }
    }
}

/// The account a record or a request names: the machine's own login when it names none.
pub(super) fn named(account: &str) -> &str {
    if account.is_empty() {
        DEFAULT_ACCOUNT_ID
    } else {
        account
    }
}

impl VendorSessions {
    /// A file system that hangs at the homes, for a test.
    #[cfg(test)]
    pub(in crate::services) fn hold_homes(&self) -> std::sync::mpsc::Sender<()> {
        self.homes.hold()
    }

    /// The settings as they are now. The registry is told whether extra accounts count.
    async fn configured_accounts(&self) -> Result<Configured, Unread> {
        let configured = Arc::clone(&self.homes.settings).configured().await?;
        self.accounts.set_multi_account_enabled(configured.enabled);
        Ok(configured)
    }

    /// The extra accounts the registry holds.
    fn set_up(&self) -> Vec<String> {
        let held = self.accounts.vendor_accounts(CLAUDE).into_iter().map(|account| account.id);
        held.filter(|id| id != DEFAULT_ACCOUNT_ID).collect()
    }

    /// Says once that a configured account cannot be used, naming its entry.
    fn broken(&self, account: &str, why: &str) {
        if self.homes.broken.lock().unwrap_or_else(PoisonError::into_inner).insert(account.to_owned()) {
            let entry = "entry=host.extra_accounts.claude";
            self.log(LogLevel::Warn, &format!("an extra vendor account cannot be used {entry} account_id={account} reason={why}"));
        }
    }

    /// Makes the home of a configured account and registers it, unless that is done.
    async fn add_account(&self, configured: &Configured, account: &str) -> Result<AccountHome, Unusable> {
        if configured.shares_a_home(account, &self.set_up()) {
            self.broken(account, "letter_case");
            return Err(Unusable::Shared);
        }
        if let Some(home) = self.accounts.home(CLAUDE, account) {
            return Ok(home);
        }
        let added = match self.homes.make(account.to_owned()).await {
            Ok(home) => self.accounts.register(CLAUDE, account, home).map_err(|err| err.code()),
            Err(code) => Err(code),
        };
        match added {
            // Registered by another call meanwhile is no failure.
            Ok(()) | Err(Code::AlreadyExists) => self.accounts.home(CLAUDE, account).ok_or(Unusable::Unknown),
            Err(code) => {
                self.broken(account, code.as_str());
                Err(Unusable::Home)
            }
        }
    }

    /// Sets up every configured account, so that each is listed from the start of the host. One
    /// limit holds for all of them: what is left is set up by its first use.
    pub(super) async fn sync_accounts(&self) -> Result<(), Unread> {
        let all = async {
            let configured = self.configured_accounts().await?;
            for account in configured.extra() {
                // Reported where it failed; a use says so again to its caller.
                let _ = self.add_account(&configured, account).await;
            }
            Ok(())
        };
        tokio::time::timeout(HOME_LIMIT, all).await.unwrap_or_else(|_| {
            self.log(LogLevel::Warn, "the extra vendor accounts were not all set up in time");
            Ok(())
        })
    }

    /// The account and the home of its CLI, as it is configured and on disk now. Only that
    /// account's files are touched.
    pub(super) async fn account_home(&self, account: &str) -> Result<(String, AccountHome), Unusable> {
        let account = named(account);
        if account == DEFAULT_ACCOUNT_ID {
            return Ok((account.to_owned(), AccountHome::default()));
        }
        let configured = self.configured_accounts().await.map_err(Unusable::Unread)?;
        if !configured.names(account) {
            return Err(Unusable::Unknown);
        }
        let home = self.add_account(&configured, account).await?;
        // Looked at again: what stood there when it was registered may stand there no longer.
        match self.homes.make(account.to_owned()).await {
            Ok(made) if made == home && !home.config_dir.is_empty() => {
                self.homes.broken.lock().unwrap_or_else(PoisonError::into_inner).remove(account);
                Ok((account.to_owned(), home))
            }
            made => {
                self.broken(account, made.err().map_or("another_home", Code::as_str));
                Err(Unusable::Home)
            }
        }
    }

    /// What the CLI's status command says of the extra account in `home`, run in the session's
    /// directory `dir`, recorded on the account.
    async fn sign_in(&self, account: &str, home: &AccountHome, dir: &Path) -> SignIn {
        let began = self.accounts.begin_check();
        let cancel = CancellationToken::new();
        let mut probe = self.adapter.probe_in(home, dir, &cancel);
        let probed = tokio::time::timeout(CHECK_LIMIT, &mut probe).await;
        if probed.is_err() {
            // Killed and awaited, not dropped.
            cancel.cancel();
            let _ = probe.await;
        }
        let probe = match probed {
            Ok(Ok(probe)) => probe,
            failed => {
                let outcome = if failed.is_err() { CheckOutcome::TimedOut } else { CheckOutcome::Failed };
                self.accounts.observe_check_failed(CLAUDE, account, began, outcome);
                return SignIn::Unknown;
            }
        };
        let (seen, sign_in) = match probe.login {
            LoginState::LoggedIn if probe.own_sign_in => (LoginState::LoggedIn, SignIn::Own),
            // The account has no sign-in of its own, whatever the CLI would run on.
            LoginState::LoggedIn => (LoginState::LoggedOut, SignIn::Borrowed),
            LoginState::LoggedOut => (LoginState::LoggedOut, SignIn::Out),
            LoginState::Unknown => (LoginState::Unknown, SignIn::Unknown),
        };
        self.accounts.observe_login(CLAUDE, account, began, seen);
        sign_in
    }

    /// The home the vendor of `info` starts in, in the directory `dir`, or why none starts.
    ///
    /// The machine's own login is never refused: its CLI reports a sign-in that is missing, as on
    /// the Go host, and a status that cannot be read must not stop every session. An extra account
    /// must be signed in with its own sign-in, and its CLI is asked at each start, as nothing else
    /// of this host checks or signs in such an account.
    pub(super) async fn account_for_launch(&self, info: &Record, dir: &Path) -> Result<AccountHome, Failed> {
        if info.vendor != CLAUDE {
            return Err(Unusable::Unknown.starting());
        }
        let (account, home) = self.account_home(&info.account_id).await.map_err(Unusable::starting)?;
        if account == DEFAULT_ACCOUNT_ID {
            return Ok(home);
        }
        match self.sign_in(&account, &home, dir).await {
            // The CLI took its time: the account may have left, and its home may have changed.
            SignIn::Own => Ok(self.account_home(&account).await.map_err(Unusable::starting)?.1),
            SignIn::Borrowed => Err(held(failure::ACCOUNT_BORROWED)),
            SignIn::Out => Err(held(failure::ACCOUNT_SIGNED_OUT)),
            SignIn::Unknown => Err(held(failure::ACCOUNT_UNCHECKED)),
        }
    }

    /// Refuses a message to a running session whose account left the configuration. Its process
    /// goes on, and can be interrupted and closed.
    pub(super) async fn account_still_served(&self, session: &str) -> Result<(), Failed> {
        if self.live(session).is_none() {
            return Ok(());
        }
        let info = self.transcripts.records().snapshot(session).await.map_err(|err| public(&err))?;
        let account = named(&info.account_id);
        if account == DEFAULT_ACCOUNT_ID {
            return Ok(());
        }
        let configured = self.configured_accounts().await.map_err(|err| unread(&err).untouched())?;
        if !configured.names(account) {
            return Err(held(failure::ACCOUNT_REMOVED));
        }
        let shared = configured.shares_a_home(account, &self.set_up());
        (!shared).then_some(()).ok_or_else(|| held(failure::ACCOUNT_CASE))
    }
}
