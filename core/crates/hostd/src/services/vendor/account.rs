//! The account a vendor process of this host runs on: the home its CLI is given, and what is
//! checked before it starts. A session keeps the account it was created on, and no path takes
//! another one for it. The port of `syncConfiguredAccounts` and `applyAccountHome`.
//!
//! No credential is read, copied or written here. The sign-in is the vendor CLI's own, kept by it
//! in the account's home, and only its status command is asked about it.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{default_primary_home, prepare_extra_home, Account, AccountHome, AccountState, LoginState, DEFAULT_ACCOUNT_ID};
use fugue_vendorstore::Session as Record;
use futures::future::BoxFuture;
use tokio_util::sync::CancellationToken;

use super::failure::{self, public, unread, Failed};
use super::start::CLAUDE;
use super::{Unread, VendorSessions};
use crate::config::LogLevel;

/// A status command that stalls tells nothing.
const CHECK_LIMIT: Duration = Duration::from_secs(10);
/// How long the making of an account's home may take.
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
}

pub(crate) trait AccountSettings: Send + Sync {
    /// The settings as the host configuration states them now.
    fn configured(self: Arc<Self>) -> BoxFuture<'static, Result<Configured, Unread>>;
}

pub(crate) trait Logins: Send + Sync {
    /// Whether the vendor's own login of the machine's account is under way.
    fn under_way(&self, vendor: &str) -> bool;
}

/// What the accounts of the host are made from.
#[derive(Clone)]
pub(crate) struct Homes {
    settings: Arc<dyn AccountSettings>,
    logins: Arc<dyn Logins>,
    data_dir: PathBuf,
    /// Where the vendors' own homes are, whose settings an extra account links.
    user_home: Option<PathBuf>,
    /// One home is made at a time.
    making: Arc<Mutex<()>>,
}

impl Homes {
    pub(crate) fn new(settings: Arc<dyn AccountSettings>, logins: Arc<dyn Logins>, data_dir: PathBuf, user_home: Option<PathBuf>) -> Self {
        Self { settings, logins, data_dir, user_home, making: Arc::default() }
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
    /// Its home cannot be made, or is not what a home has to be.
    Home,
    /// The host configuration could not be read.
    Unread(Unread),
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
            Self::Home => held(failure::ACCOUNT_HOME),
            Self::Unread(err) => unread(&err).untouched(),
        }
    }

    /// What a call that names an account is told.
    pub(super) fn named(self) -> Failed {
        match self {
            Self::Unknown => Failed::new(Code::NotFound, "the vendor account is not registered"),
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
    /// Brings the registry in line with the configuration, so that an account taken out of it is
    /// gone for this call and one added to it is there.
    pub(super) async fn sync_accounts(&self) -> Result<Configured, Unread> {
        let configured = Arc::clone(&self.homes.settings).configured().await?;
        self.accounts.set_multi_account_enabled(configured.enabled);
        for account in configured.extra() {
            if self.accounts.home(CLAUDE, account).is_some() {
                continue;
            }
            let added = match self.homes.make(account.to_owned()).await {
                Ok(home) => self.accounts.register(CLAUDE, account, home).map_err(|err| err.code()),
                Err(code) => Err(code),
            };
            // Registered by another call meanwhile is no failure.
            if let Err(code) = added.or_else(|code| if code == Code::AlreadyExists { Ok(()) } else { Err(code) }) {
                self.log(LogLevel::Warn, &format!("an extra vendor account could not be set up code={code}"));
            }
        }
        Ok(configured)
    }

    /// The account and the home of its CLI, as it is configured and on disk now.
    pub(super) async fn account_home(&self, account: &str) -> Result<(String, AccountHome), Unusable> {
        let account = named(account);
        if account == DEFAULT_ACCOUNT_ID {
            return Ok((account.to_owned(), AccountHome::default()));
        }
        let configured = self.sync_accounts().await.map_err(Unusable::Unread)?;
        if !configured.extra().any(|extra| extra == account) {
            return Err(Unusable::Unknown);
        }
        let home = self.accounts.home(CLAUDE, account).ok_or(Unusable::Unknown)?;
        // Looked at again: what stood there when it was registered may stand there no longer.
        match self.homes.make(account.to_owned()).await {
            Ok(made) if made == home && !home.config_dir.is_empty() => Ok((account.to_owned(), home)),
            Ok(_) => Err(Unusable::Home),
            Err(code) => {
                self.log(LogLevel::Warn, &format!("the home of a vendor account cannot be used code={code}"));
                Err(Unusable::Home)
            }
        }
    }

    /// What the CLI's status command says of the account in `home`, recorded on that account.
    async fn sign_in(&self, account: &str, home: &AccountHome) -> LoginState {
        let began = self.accounts.begin_check();
        let cancel = CancellationToken::new();
        let mut probe = self.adapter.probe(home, &cancel);
        let probed = tokio::time::timeout(CHECK_LIMIT, &mut probe).await;
        if probed.is_err() {
            // Killed and awaited, not dropped.
            cancel.cancel();
            let _ = probe.await;
        }
        let Ok(Ok(probe)) = probed else { return LoginState::Unknown };
        self.accounts.observe_login(CLAUDE, account, began, probe.login);
        probe.login
    }

    /// The home the vendor of `info` starts in, or why none starts.
    ///
    /// An extra account must be signed in: its CLI is asked each time, as nothing else of this
    /// host checks or signs in such an account. The machine's own login is asked only once it was
    /// seen signed out, so that a sign-in made outside the host counts at once.
    pub(super) async fn account_for_launch(&self, info: &Record) -> Result<AccountHome, Failed> {
        if info.vendor != CLAUDE {
            return Err(Unusable::Unknown.starting());
        }
        let (account, home) = self.account_home(&info.account_id).await.map_err(Unusable::starting)?;
        let own = account == DEFAULT_ACCOUNT_ID;
        if own {
            if self.homes.logins.under_way(CLAUDE) {
                return Err(held(failure::LOGIN_UNDER_WAY));
            }
            let signed_out = |known: Account| known.state == AccountState::NeedsLogin;
            if !self.accounts.account(CLAUDE, &account).is_some_and(signed_out) {
                return Ok(home);
            }
        }
        match self.sign_in(&account, &home).await {
            LoginState::LoggedIn => Ok(home),
            LoginState::LoggedOut => Err(held(failure::ACCOUNT_SIGNED_OUT)),
            LoginState::Unknown if own => Err(held(failure::ACCOUNT_SIGNED_OUT)),
            LoginState::Unknown => Err(held(failure::ACCOUNT_UNCHECKED)),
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
        let configured = self.sync_accounts().await.map_err(|err| unread(&err).untouched())?;
        let served = configured.extra().any(|extra| extra == account);
        served.then_some(()).ok_or_else(|| held(failure::ACCOUNT_REMOVED))
    }
}
