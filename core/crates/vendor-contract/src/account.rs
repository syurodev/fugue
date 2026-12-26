//! Vendor accounts in memory. The state is derived from what was observed; nothing here reads a
//! vendor credential. Quota data is untrusted and bounded.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};

mod record;

use crate::account_home::{supports_extra_accounts, validate_account_id, DEFAULT_ACCOUNT_ID};
use crate::observation::{FailureClass, RateLimit, Window};
use crate::port::{AccountHome, LoginState};
use record::{same, sanitize_window, Record};

const MAX_WINDOWS: usize = 8;
/// The utilization from which new team tasks are refused.
pub const QUOTA_GATE_THRESHOLD: f64 = 0.85;
/// The reason shown when extra accounts were ignored.
pub const EXTRA_ACCOUNTS_UNSUPPORTED: &str = "single_account_vendor";
/// Accounts of one registry: a configuration mistake cannot grow it without limit.
const MAX_ACCOUNTS: usize = 256;

macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident => $wire:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        #[allow(missing_docs)]
        pub enum $name { #[default] $($variant,)+ }

        impl $name {
            /// The wire value.
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $wire,)+ }
            }
        }
    };
}

words!(
    /// The state of an account; `unknown` is never reported as ok.
    AccountState { Unknown => "unknown", Ok => "ok", Paused => "paused", NeedsLogin => "needs_login", }
);
words!(
    /// Whether the vendor CLI was found.
    CliState { Unknown => "unknown", Installed => "installed", Missing => "not_installed", }
);
words!(
    /// How the latest login check ended; empty before the first one.
    CheckOutcome { None => "", Ok => "ok", NotInstalled => "not_installed", Failed => "failed", TimedOut => "timed_out", }
);

/// One account as the host reports it.
#[derive(Debug, Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct Account {
    pub vendor: String,
    pub id: String,
    pub state: AccountState,
    pub paused_until: Option<SystemTime>,
    pub login: LoginState,
    pub quota_known: bool,
    pub windows: Vec<Window>,
    pub updated_at: Option<SystemTime>,
    pub cli: CliState,
    pub checked_at: Option<SystemTime>,
    pub check_failed: bool,
    pub check_outcome: CheckOutcome,
    pub extra_accounts_ignored: &'static str,
}

/// A vendor the registry tracks.
#[derive(Debug, Clone)]
#[allow(missing_docs)]
pub struct AccountVendor {
    pub name: String,
    pub direct_quota: bool,
}

type OnChange = Arc<dyn Fn(&Account) + Send + Sync>;

/// The place of a check among the things that set a login, taken when it begins: a result older
/// than what the account was last told is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Began(u64);

#[derive(Default)]
struct Inner {
    multi: bool,
    /// The last [`Began`] handed out.
    begun: u64,
    vendors: HashMap<String, AccountVendor>,
    /// In registration order.
    records: Vec<Record>,
    on_change: Option<OnChange>,
}

impl Inner {
    fn find(&mut self, vendor: &str, id: &str) -> Option<&mut Record> {
        self.records.iter_mut().find(|r| r.vendor.name == vendor && r.id == id)
    }
}

/// The registry. With extra accounts disabled, every read fails closed to the default account.
pub struct Accounts {
    clock: Arc<dyn Clock>,
    inner: Mutex<Inner>,
}

fn or_default(id: &str) -> &str {
    if id.is_empty() {
        DEFAULT_ACCOUNT_ID
    } else {
        id
    }
}

impl Accounts {
    /// One default account per vendor.
    pub fn new(clock: Arc<dyn Clock>, vendors: &[AccountVendor]) -> Self {
        let mut inner = Inner::default();
        for v in vendors {
            inner.vendors.insert(v.name.clone(), v.clone());
            inner.records.push(Record::new(v.clone(), DEFAULT_ACCOUNT_ID, AccountHome::default()));
        }
        Self { clock, inner: Mutex::new(inner) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opts in to extra accounts.
    pub fn set_multi_account_enabled(&self, enabled: bool) {
        self.lock().multi = enabled;
    }

    /// Whether extra accounts are enabled.
    pub fn multi_account_enabled(&self) -> bool {
        self.lock().multi
    }

    /// Adds an extra account with its prepared home.
    pub fn register(&self, vendor: &str, id: &str, home: AccountHome) -> Result<(), Error> {
        validate_account_id(id)?;
        let mut inner = self.lock();
        let Some(known) = inner.vendors.get(vendor).cloned() else {
            return Err(Error::new(Code::InvalidArgument, "unknown vendor for account registration"));
        };
        if !supports_extra_accounts(vendor) {
            return Err(Error::new(Code::FailedPrecondition, "vendor supports a single account only"));
        }
        if inner.find(vendor, id).is_some() {
            return Err(Error::new(Code::AlreadyExists, "account already registered"));
        }
        if inner.records.len() >= MAX_ACCOUNTS {
            return Err(Error::new(Code::VendorCapacity, "too many vendor accounts"));
        }
        inner.records.push(Record::new(known, id, home));
        Ok(())
    }

    /// Removes an extra account, never the default one.
    pub fn remove(&self, vendor: &str, id: &str) -> Result<(), Error> {
        if id.is_empty() || id == DEFAULT_ACCOUNT_ID {
            return Err(Error::new(Code::InvalidArgument, "cannot remove the default vendor account"));
        }
        let mut inner = self.lock();
        let before = inner.records.len();
        inner.records.retain(|r| r.vendor.name != vendor || r.id != id);
        if inner.records.len() == before {
            return Err(Error::new(Code::NotFound, "vendor account not found"));
        }
        Ok(())
    }

    /// The callback of a visible change; it runs without the registry lock.
    pub fn set_on_change(&self, on_change: impl Fn(&Account) + Send + Sync + 'static) {
        self.lock().on_change = Some(Arc::new(on_change));
    }

    /// Call before the vendor is asked, and give the value to what records the answer.
    pub fn begin_check(&self) -> Began {
        let mut inner = self.lock();
        inner.begun += 1;
        Began(inner.begun)
    }

    fn observe(&self, vendor: &str, id: &str, apply: impl FnOnce(&mut Record, SystemTime)) {
        self.observe_if(vendor, id, |_| true, apply);
    }

    /// Records nothing when something begun after `began` already set the account's login.
    fn observe_since(&self, vendor: &str, id: &str, began: Began, apply: impl FnOnce(&mut Record, SystemTime)) {
        self.observe_if(
            vendor,
            id,
            |r| began.0 > r.newest,
            |r, now| {
                r.newest = began.0;
                apply(r, now);
            },
        );
    }

    fn observe_if(&self, vendor: &str, id: &str, fresh: impl FnOnce(&Record) -> bool, apply: impl FnOnce(&mut Record, SystemTime)) {
        let now = self.clock.now();
        let (after, notify) = {
            let mut inner = self.lock();
            let notify = inner.on_change.clone();
            let Some(record) = inner.find(vendor, or_default(id)).filter(|r| fresh(r)) else { return };
            let before = record.view(now);
            apply(record, now);
            record.updated_at = Some(now);
            let after = record.view(now);
            if same(&before, &after) {
                return;
            }
            (after, notify)
        };
        if let Some(notify) = notify {
            notify(&after);
        }
    }

    /// The login a completed check of the CLI reported; `unknown` marks the check failed and keeps
    /// the last known login.
    pub fn observe_login(&self, vendor: &str, id: &str, began: Began, login: LoginState) {
        self.observe_since(vendor, id, began, |r, now| {
            r.cli = CliState::Installed;
            if login == LoginState::Unknown {
                r.check_failed = true;
                r.check_outcome = CheckOutcome::Failed;
                return;
            }
            r.login = login;
            r.needs_login = login == LoginState::LoggedOut;
            r.checked_at = Some(now);
            r.check_failed = false;
            r.check_outcome = CheckOutcome::Ok;
        });
    }

    /// A turn of the account ran to its end, so it is signed in, whatever said otherwise before.
    pub fn observe_turn_worked(&self, vendor: &str, id: &str) {
        let began = self.begin_check();
        self.observe_if(
            vendor,
            id,
            |r| r.needs_login && began.0 > r.newest,
            |r, _| {
                r.newest = began.0;
                r.needs_login = false;
                r.login = LoginState::LoggedIn;
            },
        );
    }

    /// Records that configured extra accounts were ignored.
    pub fn note_extra_accounts_ignored(&self, vendor: &str) {
        self.observe(vendor, "", |r, _| r.extra_ignored = EXTRA_ACCOUNTS_UNSUPPORTED);
    }

    /// A check did not find the CLI.
    pub fn observe_cli_missing(&self, vendor: &str, began: Began) {
        self.observe_since(vendor, "", began, |r, now| {
            r.cli = CliState::Missing;
            r.login = LoginState::Unknown;
            r.needs_login = false;
            r.checked_at = Some(now);
            r.check_failed = false;
            r.check_outcome = CheckOutcome::NotInstalled;
        });
    }

    /// A check could not finish; the last known state stays.
    pub fn observe_check_failed(&self, vendor: &str, id: &str, began: Began, outcome: CheckOutcome) {
        self.observe_since(vendor, id, began, |r, _| {
            r.check_failed = true;
            r.check_outcome = outcome;
        });
    }

    /// Merges the windows of one observation; bad ones are dropped and nothing known is evicted.
    pub fn observe_quota(&self, vendor: &str, id: &str, limit: &RateLimit) {
        self.observe(vendor, id, |r, now| {
            if limit.complete {
                r.windows.clear();
            }
            for w in limit.windows.iter().take(MAX_WINDOWS).filter_map(|w| sanitize_window(w, now)) {
                if r.windows.contains_key(&w.name) || r.windows.len() < MAX_WINDOWS {
                    r.windows.insert(w.name.clone(), w);
                }
            }
        });
    }

    /// A classified failed turn: only `auth` changes the account.
    pub fn observe_failure(&self, vendor: &str, id: &str, class: FailureClass) {
        if class == FailureClass::Auth {
            // Newer than every check under way.
            self.observe_since(vendor, id, self.begin_check(), |r, _| r.needs_login = true);
        }
    }

    /// Pauses an account for `duration` when no later reset is set.
    pub fn mark_quota_cooldown(&self, vendor: &str, id: &str, duration: Duration) {
        if duration.is_zero() {
            return;
        }
        self.observe(vendor, id, |r, now| r.cooldown_until = r.cooldown_until.max(now.checked_add(duration)));
    }

    fn views(&self, keep: impl Fn(&Record) -> bool) -> Vec<Account> {
        let now = self.clock.now();
        let inner = self.lock();
        inner.records.iter().filter(|r| (inner.multi || r.id == DEFAULT_ACCOUNT_ID) && keep(r)).map(|r| r.view(now)).collect()
    }

    /// Every active account in registration order.
    pub fn snapshot(&self) -> Vec<Account> {
        self.views(|_| true)
    }

    /// The active accounts of one vendor.
    pub fn vendor_accounts(&self, vendor: &str) -> Vec<Account> {
        self.views(|r| r.vendor.name == vendor)
    }

    /// One account.
    pub fn account(&self, vendor: &str, id: &str) -> Option<Account> {
        self.views(|r| r.vendor.name == vendor && r.id == or_default(id)).pop()
    }

    /// The home of one account.
    pub fn home(&self, vendor: &str, id: &str) -> Option<AccountHome> {
        let id = or_default(id);
        let mut inner = self.lock();
        if !inner.multi && id != DEFAULT_ACCOUNT_ID {
            return None;
        }
        inner.find(vendor, id).map(|r| r.home.clone())
    }

    /// Whether any account of the vendor may accept new team tasks; an unknown vendor may.
    pub fn quota_allows(&self, vendor: &str) -> bool {
        let accounts = self.vendor_accounts(vendor);
        let now = self.clock.now();
        accounts.is_empty() || accounts.iter().any(|a| account_allows(a, now))
    }

    /// Whether one account may.
    pub fn quota_allows_account(&self, vendor: &str, id: &str) -> bool {
        let now = self.clock.now();
        self.account(vendor, id).is_some_and(|a| account_allows(&a, now))
    }
}

fn gates(w: &Window) -> bool {
    w.utilization >= QUOTA_GATE_THRESHOLD || w.status == "rejected"
}

fn account_allows(account: &Account, now: SystemTime) -> bool {
    !matches!(account.state, AccountState::Paused | AccountState::NeedsLogin)
        && !account.windows.iter().any(|w| gates(w) && w.resets_at.is_none_or(|t| t > now))
}

/// The earliest future reset across paused or gate-blocked accounts.
pub fn next_quota_reset(accounts: &[Account], now: SystemTime) -> Option<SystemTime> {
    accounts
        .iter()
        .filter(|a| a.state != AccountState::NeedsLogin)
        .flat_map(|a| {
            let paused = a.paused_until.filter(|_| a.state == AccountState::Paused);
            a.windows.iter().filter(|w| gates(w)).filter_map(|w| w.resets_at).chain(paused)
        })
        .filter(|&t| t > now)
        .min()
}
