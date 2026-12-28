//! The accounts store: a GPUI model over `AccountsState` that sends the user's choices to the link as
//! commands and folds the link's answers and topic messages back in. The view observes it and never sees
//! the hostlink. It is the template store: state in `accounts_model.rs`, wording in `accounts_errors.rs`,
//! the entity and its commands here.

use std::collections::HashMap;

use fugue_hostlink::{Account, AccountsCommand, AccountsUpdate, Command, Handle, LoginCode, QuotaWindow};
use gpui::{Context, EventEmitter};

use crate::accounts_errors::{classify, Op};
use crate::accounts_model::{AccountsState, LoginEntry, LOGIN_LOGGED_IN, STALE_AFTER_MS};
use crate::clock::{rfc3339, Clock};

/// What a view may react to besides a plain redraw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountsEvent {
    /// A login attempt of this vendor is over or was replaced (finished, failed, cancelled, dropped from a
    /// snapshot, or a new login id): its code field has nothing left to send to.
    LoginEnded { vendor: String },
    /// The host took the code of this vendor, or refused it for good: the field is spent. After a transient
    /// failure there is no such event, and the field keeps the text for the retry.
    CodeAccepted { vendor: String },
}

/// Whether the pane's first check on open is still to run: it waits for the first list, then checks every
/// vendor only when the newest check is older than a minute.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenCheck {
    Idle,
    Waiting,
}

pub struct AccountsStore {
    state: AccountsState,
    /// `None` in demo mode and when the link thread did not start: commands go nowhere.
    host: Option<Handle>,
    open_check: OpenCheck,
}

impl EventEmitter<AccountsEvent> for AccountsStore {}

impl AccountsStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self { state: AccountsState::default(), host, open_check: OpenCheck::Idle }
    }

    /// The demo's accounts: Claude in the middle of its windows, resets counted from now.
    pub(crate) fn demo() -> Self {
        let now = Clock::system().now_ms;
        let window = |name: &str, utilization, minutes: i64| QuotaWindow {
            name: name.into(),
            utilization,
            resets_at: rfc3339(now + minutes * 60_000),
            status: "allowed".into(),
            ..QuotaWindow::default()
        };
        let claude = Account {
            vendor: "claude".into(),
            state: "ok".into(),
            login: LOGIN_LOGGED_IN.into(),
            quota_known: true,
            windows: vec![window("five_hour", 0.42, 135), window("seven_day", 0.78, 4_420)],
            updated_at: rfc3339(now - 120_000),
            checked_at: rfc3339(now - 120_000),
            ..Account::default()
        };
        let mut store = Self::new(None);
        store.state.apply_snapshot("", vec![claude]);
        store
    }

    pub fn state(&self) -> &AccountsState {
        &self.state
    }

    #[cfg(test)]
    pub(crate) fn state_mut_for_test(&mut self) -> &mut AccountsState {
        &mut self.state
    }

    /// True while the first list has not arrived and nothing failed.
    pub fn is_loading(&self) -> bool {
        self.host.is_some() && !self.state.has_snapshot && self.state.list_error.is_none()
    }

    fn send(&self, command: AccountsCommand) -> bool {
        match &self.host {
            Some(host) => host.send(Command::Accounts(command)),
            None => false,
        }
    }

    /// The pane was opened: check every vendor once if the newest check is older than a minute.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.open_check = OpenCheck::Waiting;
        self.check_on_open(cx);
    }

    fn check_on_open(&mut self, cx: &mut Context<Self>) {
        if self.open_check != OpenCheck::Waiting || (!self.state.has_snapshot && self.state.list_error.is_none()) {
            return;
        }
        self.open_check = OpenCheck::Idle;
        if self.state.is_stale(Clock::system().now_ms, STALE_AFTER_MS) {
            self.refresh_all(cx);
        }
    }

    /// Runs the vendors' CLI probes on the host, every vendor at once.
    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        if self.state.refreshing || !self.send(AccountsCommand::Check { vendors: Vec::new() }) {
            return;
        }
        self.state.begin_check(&[]);
        cx.notify();
    }

    /// Checks one vendor again.
    pub fn retry_vendor(&mut self, vendor: &str, cx: &mut Context<Self>) {
        if self.state.checking.contains(vendor) || !self.send(AccountsCommand::Check { vendors: vec![vendor.to_owned()] }) {
            return;
        }
        self.state.begin_check(&[vendor.to_owned()]);
        cx.notify();
    }

    pub fn start_login(&mut self, vendor: &str, cx: &mut Context<Self>) {
        if self.state.logins.get(vendor).is_some_and(LoginEntry::is_active)
            || !self.send(AccountsCommand::StartLogin { vendor: vendor.to_owned() })
        {
            return;
        }
        self.state.begin_start_login(vendor);
        cx.notify();
    }

    pub fn cancel_login(&mut self, vendor: &str, cx: &mut Context<Self>) {
        if self.state.logins.contains_key(vendor) && self.send(AccountsCommand::CancelLogin { vendor: vendor.to_owned() }) {
            self.state.begin_cancel_login(vendor);
            cx.notify();
        }
    }

    /// Relays a pasted code to the running login. The code moves to the link and is dropped here: the store
    /// keeps no copy, only the id of the command that carries it (so a retry is the same command). Returns
    /// false when nothing was sent, so the caller keeps what the user typed.
    pub fn submit_code(&mut self, vendor: &str, code: LoginCode, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.state.logins.get(vendor) else { return false };
        if code.is_empty() || entry.login_id.is_empty() || entry.submitting_code {
            return false;
        }
        if !code.is_valid() {
            self.state.reject_code(vendor, classify("invalid_argument", Op::SubmitCode, vendor).message);
            cx.notify();
            return false;
        }
        let login_id = entry.login_id.clone();
        let fresh = uuid::Uuid::new_v4().to_string();
        let command_id = self.state.begin_submit_code(vendor, &fresh);
        let sent = self.send(AccountsCommand::SubmitCode { vendor: vendor.to_owned(), login_id, command_id, code });
        if !sent {
            // Nothing left the app: say so, stop the spinner and keep the text. This is not a sent code.
            self.state.finish_submit_code(vendor, Some(classify("unavailable", Op::SubmitCode, vendor)));
        }
        cx.notify();
        sent
    }

    pub fn dismiss_login(&mut self, vendor: &str, cx: &mut Context<Self>) {
        self.state.dismiss_login(vendor);
        cx.notify();
    }

    /// Each vendor's login id and whether it is running: what a code field is typed for.
    fn login_ids(&self) -> HashMap<String, (String, bool)> {
        self.state.logins.iter().map(|(v, e)| (v.clone(), (e.login_id.clone(), e.is_active()))).collect()
    }

    /// Folds in what the link reported: a topic message or the answer to a command.
    pub fn apply(&mut self, update: AccountsUpdate, cx: &mut Context<Self>) {
        let before = self.login_ids();
        let mut accepted = false;
        let mut code_vendor = String::new();
        match update {
            AccountsUpdate::Snapshot { incarnation, accounts } => self.state.apply_snapshot(&incarnation, accounts),
            AccountsUpdate::Changed(account) => self.state.apply_account_changed(account),
            AccountsUpdate::LoginSnapshot { incarnation, logins } => self.state.apply_login_snapshot(&incarnation, logins),
            AccountsUpdate::Progress(progress) => self.state.apply_login_progress(&progress),
            AccountsUpdate::Listed(Ok(accounts)) => self.state.apply_snapshot("", accounts),
            AccountsUpdate::Listed(Err(failure)) => self.state.list_error = Some(classify(&failure.code, Op::List, "").message),
            AccountsUpdate::Checked { vendors, result } => {
                let result = result.map_err(|f| classify(&f.code, Op::Check, "").message);
                self.state.finish_check(&vendors, result);
            }
            AccountsUpdate::LoginStarted { vendor, result } => {
                let result = result.map_err(|f| classify(&f.code, Op::StartLogin, &vendor));
                self.state.finish_start_login(&vendor, result);
            }
            AccountsUpdate::LoginCancelled { vendor, result } => {
                self.state.finish_cancel_login(&vendor, result.err().map(|f| classify(&f.code, Op::CancelLogin, &vendor)));
            }
            AccountsUpdate::CodeSubmitted { vendor, login_id, result } => {
                // The answer of an attempt that is gone (another login id) says nothing about this one.
                if self.state.logins.get(&vendor).is_some_and(|e| e.login_id == login_id) {
                    accepted = self.state.finish_submit_code(&vendor, result.err().map(|f| classify(&f.code, Op::SubmitCode, &vendor)));
                    code_vendor = vendor;
                }
            }
        }
        let after = self.login_ids();
        for (vendor, (login_id, _)) in before {
            if after.get(&vendor).is_none_or(|(id, active)| !active || *id != login_id) {
                cx.emit(AccountsEvent::LoginEnded { vendor });
            }
        }
        if accepted {
            cx.emit(AccountsEvent::CodeAccepted { vendor: code_vendor });
        }
        self.check_on_open(cx);
        cx.notify();
    }
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
