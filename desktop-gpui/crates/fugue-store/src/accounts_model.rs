//! The accounts state and every transition on it, ported from `desktop/src/renderer/data/accountsModel.ts`:
//! the quota merge (client state), the login attempts, the in-flight checks. It holds no GPUI and no
//! hostlink call, so each rule is a plain test. The client only shows what the host reports: a login or
//! quota state is never guessed.

use std::collections::{HashMap, HashSet};

use fugue_hostlink::{Account, LoginProgress, VendorKind};

use crate::clock::parse_rfc3339_ms;

pub const CLI_NOT_INSTALLED: &str = "not_installed";
pub const LOGIN_LOGGED_IN: &str = "logged_in";
pub const LOGIN_LOGGED_OUT: &str = "logged_out";
pub const CHECK_OUTCOME_TIMED_OUT: &str = "timed_out";
/// Reason code: extra accounts configured for a vendor that allows one account only were ignored.
pub const EXTRA_ACCOUNTS_UNSUPPORTED: &str = "single_account_vendor";
pub const QUOTA_STATUS_ALLOWED_WARNING: &str = "allowed_warning";
pub const QUOTA_STATUS_REJECTED: &str = "rejected";

pub const LOGIN_STATE_STARTED: &str = "started";
pub const LOGIN_STATE_WAITING: &str = "waiting";
pub const LOGIN_STATE_SUCCEEDED: &str = "succeeded";
pub const LOGIN_STATE_FAILED: &str = "failed";
pub const LOGIN_STATE_CANCELLED: &str = "cancelled";
pub const LOGIN_STATE_TIMED_OUT: &str = "timed_out";
pub const LOGIN_STATE_NEEDS_TERMINAL: &str = "needs_terminal";
pub const LOGIN_STATE_UNSUPPORTED: &str = "unsupported";

/// How old the newest login check may be before opening the pane checks again.
pub const STALE_AFTER_MS: i64 = 60_000;

/// An account's state as the host sent it; anything unexpected reads as `Unknown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountState {
    Ok,
    Paused,
    NeedsLogin,
    Unknown,
}

impl AccountState {
    pub fn parse(state: &str) -> Self {
        match state {
            "ok" => Self::Ok,
            "paused" => Self::Paused,
            "needs_login" => Self::NeedsLogin,
            _ => Self::Unknown,
        }
    }
}

/// A host quota gate as a fraction in (0, 1]; anything else means no gate.
pub fn sanitize_quota_gate(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        value.min(1.0)
    }
}

pub fn is_running_login_state(state: &str) -> bool {
    state == LOGIN_STATE_STARTED || state == LOGIN_STATE_WAITING
}

/// A transient failure keeps the command id of a code submission, so a retry is the same command.
pub fn is_transient_code_submit_error(code: &str) -> bool {
    matches!(code, "" | "unavailable" | "deadline_exceeded")
}

/// One vendor's login attempt as the pane shows it. It never holds a pasted code: only the id of the
/// command that carried one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoginEntry {
    pub vendor: String,
    pub login_id: String,
    pub state: String,
    /// Relayed from the vendor CLI: untrusted plain text.
    pub prompt: String,
    pub error_message: String,
    pub code_error: String,
    /// Reused across transient retries of one submission until it is accepted or the attempt changes or ends.
    pub pending_code_command_id: String,
    pub starting: bool,
    pub cancelling: bool,
    pub submitting_code: bool,
    pub code_sent: bool,
}

impl LoginEntry {
    pub fn is_active(&self) -> bool {
        self.starting || is_running_login_state(&self.state)
    }

    /// Folds a progress message into the entry, keeping the submission state while the same attempt runs.
    fn merged(prev: Option<&LoginEntry>, progress: &LoginProgress) -> Self {
        let running = is_running_login_state(&progress.state);
        let keep = prev.filter(|p| running && (p.login_id.is_empty() || p.login_id == progress.login_id));
        Self {
            vendor: progress.vendor.clone(),
            login_id: progress.login_id.clone(),
            state: progress.state.clone(),
            prompt: progress.prompt.clone(),
            error_message: String::new(),
            code_error: keep.map(|p| p.code_error.clone()).unwrap_or_default(),
            pending_code_command_id: keep.map(|p| p.pending_code_command_id.clone()).unwrap_or_default(),
            starting: false,
            cancelling: keep.is_some_and(|p| p.cancelling),
            submitting_code: keep.is_some_and(|p| p.submitting_code),
            code_sent: keep.is_some_and(|p| p.code_sent),
        }
    }
}

/// How a login call failed: the code and the safe sentence the store worded for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginFailure {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct AccountsState {
    pub incarnation: String,
    pub has_snapshot: bool,
    /// Vendors in the order the host listed them.
    pub order: Vec<String>,
    pub accounts: HashMap<String, Account>,
    pub logins: HashMap<String, LoginEntry>,
    /// A full Refresh (every vendor) is in flight.
    pub refreshing: bool,
    /// Vendors with a single-vendor Retry in flight.
    pub checking: HashSet<String>,
    pub list_error: Option<String>,
}

fn normalized(mut account: Account) -> Account {
    account.quota_gate = sanitize_quota_gate(account.quota_gate);
    for window in &mut account.windows {
        if !window.utilization.is_finite() {
            window.utilization = 0.0;
        }
    }
    account
}

impl AccountsState {
    /// The accounts in host order.
    pub fn list(&self) -> impl Iterator<Item = &Account> {
        self.order.iter().filter_map(|vendor| self.accounts.get(vendor))
    }

    /// The account a session of `vendor` runs on; `None` for a vendor the host does not list.
    pub fn of(&self, vendor: VendorKind) -> Option<&Account> {
        let id = match vendor {
            VendorKind::Claude => "claude",
            VendorKind::Codex => "codex",
            VendorKind::Agy => "agy",
            VendorKind::Other => return None,
        };
        self.accounts.get(id)
    }

    /// How many accounts are paused or need a sign-in.
    pub fn needs_attention(&self) -> usize {
        self.list().filter(|a| matches!(AccountState::parse(&a.state), AccountState::Paused | AccountState::NeedsLogin)).count()
    }

    /// The newest parseable `checked_at`, in epoch milliseconds.
    pub fn newest_check_ms(&self) -> Option<i64> {
        self.list().filter_map(|a| parse_rfc3339_ms(&a.checked_at)).max()
    }

    /// Whether opening the pane should check every vendor: the newest check is older than `after_ms`, or none exists.
    pub fn is_stale(&self, now_ms: i64, after_ms: i64) -> bool {
        self.newest_check_ms().is_none_or(|newest| now_ms - newest > after_ms)
    }

    fn reset_if_incarnation_changed(&mut self, incarnation: &str) {
        if !incarnation.is_empty() && incarnation != self.incarnation {
            *self = Self { incarnation: incarnation.to_owned(), ..Self::default() };
        }
    }

    /// Reconciles the state with `ListAccounts` or a `quota` snapshot (empty incarnation for the call).
    pub fn apply_snapshot(&mut self, incarnation: &str, accounts: Vec<Account>) {
        self.reset_if_incarnation_changed(incarnation);
        self.order.clear();
        self.accounts.clear();
        for raw in accounts.into_iter().filter(|a| !a.vendor.is_empty()) {
            let account = normalized(raw);
            if !self.accounts.contains_key(&account.vendor) {
                self.order.push(account.vendor.clone());
            }
            self.accounts.insert(account.vendor.clone(), account);
        }
        self.has_snapshot = true;
        self.list_error = None;
    }

    /// Folds one `quota.account_changed` event in: the vendor's account is replaced, its place kept.
    pub fn apply_account_changed(&mut self, raw: Account) {
        if raw.vendor.is_empty() {
            return;
        }
        let account = normalized(raw);
        if !self.accounts.contains_key(&account.vendor) {
            self.order.push(account.vendor.clone());
        }
        self.accounts.insert(account.vendor.clone(), account);
        self.has_snapshot = true;
    }

    /// Reconciles the running logins with a `login` snapshot: a running entry the host no longer lists is dropped.
    pub fn apply_login_snapshot(&mut self, incarnation: &str, logins: Vec<LoginProgress>) {
        self.reset_if_incarnation_changed(incarnation);
        let running: HashMap<String, LoginProgress> =
            logins.into_iter().filter(|l| !l.vendor.is_empty()).map(|l| (l.vendor.clone(), l)).collect();
        self.logins.retain(|vendor, entry| running.contains_key(vendor) || entry.starting || !is_running_login_state(&entry.state));
        for (vendor, progress) in running {
            let merged = LoginEntry::merged(self.logins.get(&vendor), &progress);
            self.logins.insert(vendor, merged);
        }
    }

    pub fn apply_login_progress(&mut self, progress: &LoginProgress) {
        if progress.vendor.is_empty() {
            return;
        }
        let merged = LoginEntry::merged(self.logins.get(&progress.vendor), progress);
        self.logins.insert(progress.vendor.clone(), merged);
    }

    /// Marks a check in flight: every vendor for an empty list, else the named ones.
    pub fn begin_check(&mut self, vendors: &[String]) {
        if vendors.is_empty() {
            self.refreshing = true;
        } else {
            self.checking.extend(vendors.iter().filter(|v| !v.is_empty()).cloned());
        }
    }

    /// Ends a check: with accounts they replace the list, with an error it is shown.
    pub fn finish_check(&mut self, vendors: &[String], result: Result<Vec<Account>, String>) {
        if vendors.is_empty() {
            self.refreshing = false;
        } else {
            for vendor in vendors {
                self.checking.remove(vendor);
            }
        }
        match result {
            Ok(accounts) => self.apply_snapshot("", accounts),
            Err(message) => self.list_error = Some(message),
        }
    }

    pub fn begin_start_login(&mut self, vendor: &str) {
        if vendor.is_empty() || self.logins.get(vendor).is_some_and(LoginEntry::is_active) {
            return;
        }
        let entry =
            LoginEntry { vendor: vendor.to_owned(), state: LOGIN_STATE_STARTED.to_owned(), starting: true, ..LoginEntry::default() };
        self.logins.insert(vendor.to_owned(), entry);
    }

    pub fn finish_start_login(&mut self, vendor: &str, outcome: Result<String, LoginFailure>) {
        if vendor.is_empty() {
            return;
        }
        let mut cur = self.logins.get(vendor).cloned().unwrap_or_else(|| LoginEntry { vendor: vendor.to_owned(), ..LoginEntry::default() });
        cur.starting = false;
        match outcome {
            Err(failure) if matches!(failure.code.as_str(), "failed_precondition" | "login.unsupported") => {
                cur.state = LOGIN_STATE_UNSUPPORTED.to_owned();
                cur.error_message = failure.message;
                cur.prompt.clear();
            }
            Err(failure) if failure.code == "already_exists" => cur.error_message = failure.message,
            Err(failure) => {
                cur.state = LOGIN_STATE_FAILED.to_owned();
                cur.error_message = failure.message;
            }
            Ok(login_id) => {
                cur.error_message.clear();
                if cur.login_id.is_empty() {
                    cur.login_id = login_id;
                }
                if cur.state.is_empty() {
                    cur.state = LOGIN_STATE_STARTED.to_owned();
                }
            }
        }
        self.logins.insert(vendor.to_owned(), cur);
    }

    pub fn begin_cancel_login(&mut self, vendor: &str) {
        if let Some(entry) = self.logins.get_mut(vendor) {
            entry.cancelling = true;
        }
    }

    pub fn finish_cancel_login(&mut self, vendor: &str, failure: Option<LoginFailure>) {
        let Some(entry) = self.logins.get_mut(vendor) else { return };
        match failure {
            Some(f) if f.code == "not_found" && is_running_login_state(&entry.state) => {
                self.logins.remove(vendor);
            }
            Some(f) => {
                entry.cancelling = false;
                entry.error_message = f.message;
            }
            None => entry.cancelling = false,
        }
    }

    /// Marks a code submission in flight and returns the command id to send: the pending one of this
    /// attempt, else `fresh`.
    pub fn begin_submit_code(&mut self, vendor: &str, fresh: &str) -> String {
        let Some(entry) = self.logins.get_mut(vendor) else { return fresh.to_owned() };
        if entry.pending_code_command_id.is_empty() {
            entry.pending_code_command_id = fresh.to_owned();
        }
        entry.submitting_code = true;
        entry.code_error.clear();
        entry.pending_code_command_id.clone()
    }

    /// Settles a code submit. Returns true when the code is spent and its field can be emptied: the host took
    /// it, or refused it for good. After a transient failure it is false: the retry sends the same text under
    /// the same command id, and the host answers a repeated id from its cache.
    pub fn finish_submit_code(&mut self, vendor: &str, failure: Option<LoginFailure>) -> bool {
        let Some(entry) = self.logins.get_mut(vendor) else { return false };
        entry.submitting_code = false;
        match failure {
            Some(f) => {
                if !is_transient_code_submit_error(&f.code) {
                    entry.pending_code_command_id.clear();
                }
                entry.code_error = f.message;
            }
            None => {
                entry.code_sent = true;
                entry.code_error.clear();
                entry.pending_code_command_id.clear();
            }
        }
        entry.pending_code_command_id.is_empty()
    }

    /// Shows why a code was not sent (it failed the host's rule before leaving the app).
    pub fn reject_code(&mut self, vendor: &str, message: String) {
        if let Some(entry) = self.logins.get_mut(vendor) {
            entry.code_error = message;
        }
    }

    /// Removes a finished attempt from view; a running one stays.
    pub fn dismiss_login(&mut self, vendor: &str) {
        if self.logins.get(vendor).is_some_and(|e| !e.is_active()) {
            self.logins.remove(vendor);
        }
    }
}

#[cfg(test)]
#[path = "accounts_model_tests.rs"]
mod tests;
