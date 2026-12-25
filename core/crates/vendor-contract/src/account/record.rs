//! One account's observed facts and the view the host reports.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use super::{Account, AccountState, AccountVendor, CheckOutcome, CliState};
use crate::observation::Window;
use crate::port::{AccountHome, LoginState};
use crate::text::{sanitize_quota_text, MAX_QUOTA_GROUP_CHARS, MAX_QUOTA_LABEL_CHARS};

const MAX_WINDOW_NAME: usize = 32;
const MAX_RESET_HORIZON: Duration = Duration::from_secs(400 * 24 * 3600);

pub(super) struct Record {
    pub(super) vendor: AccountVendor,
    pub(super) id: String,
    pub(super) home: AccountHome,
    pub(super) login: LoginState,
    pub(super) needs_login: bool,
    pub(super) cooldown_until: Option<SystemTime>,
    pub(super) windows: BTreeMap<String, Window>,
    pub(super) updated_at: Option<SystemTime>,
    pub(super) cli: CliState,
    pub(super) checked_at: Option<SystemTime>,
    pub(super) check_failed: bool,
    pub(super) check_outcome: CheckOutcome,
    pub(super) extra_ignored: &'static str,
    /// The [`super::Began`] of what last set the login.
    pub(super) newest: u64,
}

impl Record {
    pub(super) fn new(vendor: AccountVendor, id: &str, home: AccountHome) -> Self {
        Self {
            vendor,
            id: id.to_owned(),
            home,
            login: LoginState::Unknown,
            needs_login: false,
            cooldown_until: None,
            windows: BTreeMap::new(),
            updated_at: None,
            cli: CliState::Unknown,
            checked_at: None,
            check_failed: false,
            check_outcome: CheckOutcome::None,
            extra_ignored: "",
            newest: 0,
        }
    }

    pub(super) fn view(&self, now: SystemTime) -> Account {
        let windows: Vec<Window> = self.windows.values().cloned().collect();
        let exhausted = |w: &Window| w.status == "rejected" || w.utilization >= 1.0;
        let future = |at: Option<SystemTime>| at.filter(|&t| t > now);
        let mut paused = windows.iter().filter(|w| exhausted(w)).filter_map(|w| future(w.resets_at)).max();
        paused = paused.max(future(self.cooldown_until));
        let state = if self.needs_login {
            paused = None;
            AccountState::NeedsLogin
        } else if paused.is_some() {
            AccountState::Paused
        } else if self.login == LoginState::Unknown {
            AccountState::Unknown
        } else {
            AccountState::Ok
        };
        Account {
            vendor: self.vendor.name.clone(),
            id: self.id.clone(),
            state,
            paused_until: paused,
            login: self.login,
            quota_known: self.vendor.direct_quota,
            windows,
            updated_at: self.updated_at,
            cli: self.cli,
            checked_at: self.checked_at,
            check_failed: self.check_failed,
            check_outcome: self.check_outcome,
            extra_accounts_ignored: self.extra_ignored,
        }
    }
}

pub(super) fn same(x: &Account, y: &Account) -> bool {
    let mut y = y.clone();
    y.updated_at = x.updated_at;
    *x == y
}

pub(super) fn sanitize_window(w: &Window, now: SystemTime) -> Option<Window> {
    let name_ok = !w.name.is_empty()
        && w.name.len() <= MAX_WINDOW_NAME
        && w.name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !name_ok || !w.utilization.is_finite() || w.utilization < 0.0 {
        return None;
    }
    let horizon = now.checked_add(MAX_RESET_HORIZON);
    let status = matches!(w.status.as_str(), "allowed" | "allowed_warning" | "rejected");
    Some(Window {
        name: w.name.clone(),
        utilization: w.utilization.min(1.0),
        resets_at: w.resets_at.filter(|&t| t > now && horizon.is_some_and(|h| t < h)),
        status: if status { w.status.clone() } else { String::new() },
        group: sanitize_quota_text(&w.group, MAX_QUOTA_GROUP_CHARS),
        label: sanitize_quota_text(&w.label, MAX_QUOTA_LABEL_CHARS),
    })
}
