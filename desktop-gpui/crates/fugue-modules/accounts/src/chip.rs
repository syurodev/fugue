//! The login status chip of an account card, with the precedence of DA-E23, ported from
//! `accountLoginChip` and its neighbours in `accountsHelpers.ts`. The chip is a value: the view maps its
//! tone to a Kit colour.

use fugue_kit::{Tokens, Tone};
use fugue_store::{
    Account, AccountState, Clock, CHECK_OUTCOME_TIMED_OUT, CLI_NOT_INSTALLED, EXTRA_ACCOUNTS_UNSUPPORTED, LOGIN_LOGGED_IN, LOGIN_LOGGED_OUT,
};

use crate::age::{format_age, format_paused_chip};
use crate::vendor::vendor_display_name;

pub const CHIP_NOT_INSTALLED: &str = "Not installed";
pub const CHIP_NEEDS_SIGN_IN: &str = "Needs sign-in";
pub const CHIP_CHECKING: &str = "Checking…";
pub const CHIP_COULDNT_CHECK: &str = "Couldn't check";
pub const CHIP_SIGNED_IN: &str = "Signed in";

/// How a chip is coloured; `Neutral` is the plain muted pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipTone {
    Neutral,
    Info,
    Success,
    Warning,
    Danger,
}

/// The Kit colours of a tone, the one place a `ChipTone` becomes a colour.
pub fn tone(tokens: &Tokens, tone: ChipTone) -> Tone {
    match tone {
        ChipTone::Neutral => tokens.tone_neutral,
        ChipTone::Info => tokens.tone_info,
        ChipTone::Success => tokens.tone_success,
        ChipTone::Warning => tokens.tone_warning,
        ChipTone::Danger => tokens.tone_danger,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginChip {
    pub text: String,
    pub tone: ChipTone,
    pub busy: bool,
    pub check_icon: bool,
    pub retry: bool,
    pub sign_in: bool,
    /// A muted line under the header that replaces the quota rows when the CLI is missing or a check failed.
    pub hint: String,
}

impl LoginChip {
    fn new(text: impl Into<String>, tone: ChipTone) -> Self {
        Self { text: text.into(), tone, busy: false, check_icon: false, retry: false, sign_in: false, hint: String::new() }
    }
}

/// Picks the card's single login chip in strict precedence:
/// Not installed > Needs sign-in > Paused · <remaining> > Checking… > Couldn't check > Signed in.
pub fn account_login_chip(acc: &Account, clock: &Clock, checking: bool, check_err: bool) -> LoginChip {
    let state = AccountState::parse(&acc.state);
    if acc.cli == CLI_NOT_INSTALLED {
        let hint = format!("The {} CLI was not found on PATH. Install it, then press Refresh.", acc.vendor);
        return LoginChip { hint, ..LoginChip::new(CHIP_NOT_INSTALLED, ChipTone::Neutral) };
    }
    if state == AccountState::NeedsLogin {
        return LoginChip { sign_in: true, ..LoginChip::new(CHIP_NEEDS_SIGN_IN, ChipTone::Danger) };
    }
    if state == AccountState::Paused {
        return LoginChip::new(format_paused_chip(&acc.paused_until, clock), ChipTone::Warning);
    }
    if acc.checked_at.is_empty() && !acc.check_failed && (checking || !check_err) {
        return LoginChip { busy: true, ..LoginChip::new(CHIP_CHECKING, ChipTone::Neutral) };
    }
    if acc.check_failed || acc.checked_at.is_empty() || state != AccountState::Ok {
        return LoginChip {
            retry: true,
            hint: couldnt_check_hint(acc, clock.now_ms),
            ..LoginChip::new(CHIP_COULDNT_CHECK, ChipTone::Neutral)
        };
    }
    LoginChip { check_icon: true, ..LoginChip::new(CHIP_SIGNED_IN, ChipTone::Success) }
}

pub fn couldnt_check_hint(acc: &Account, now_ms: i64) -> String {
    let last = format!("Last known: {}.", last_known_login(acc, now_ms));
    if acc.check_outcome == CHECK_OUTCOME_TIMED_OUT {
        format!("The {} CLI did not answer within 10s. {last}", acc.vendor)
    } else {
        format!("Couldn't read {}'s sign-in status. {last}", acc.vendor)
    }
}

pub fn last_known_login(acc: &Account, now_ms: i64) -> String {
    let what = match acc.login.as_str() {
        LOGIN_LOGGED_IN => "signed in",
        LOGIN_LOGGED_OUT => "signed out",
        _ => return "not known".to_owned(),
    };
    let age = format_age(&acc.checked_at, now_ms);
    if age.is_empty() {
        what.to_owned()
    } else {
        format!("{what} ({age})")
    }
}

/// The muted `checked <age>` header text, empty when there is no check time or the last check failed.
pub fn checked_label(acc: &Account, now_ms: i64) -> String {
    if acc.check_failed {
        return String::new();
    }
    let age = format_age(&acc.checked_at, now_ms);
    if age.is_empty() {
        age
    } else {
        format!("checked {age}")
    }
}

/// The muted note of an account with no quota windows; empty when there is nothing honest to say.
pub fn empty_quota_message(account: &Account) -> String {
    let needs_login = AccountState::parse(&account.state) == AccountState::NeedsLogin;
    // A signed-out Antigravity account has no quota to report yet: it appears with the next check after sign-in.
    if account.vendor == "agy" && account.quota_known && needs_login {
        return String::new();
    }
    if !account.quota_known {
        return format!("Quota usage isn't reported by {}.", vendor_display_name(&account.vendor));
    }
    // Antigravity states its quota at check time, and not for an API-key login: an empty list is no quota to show.
    if account.vendor == "agy" {
        return "No quota reported for this account.".to_owned();
    }
    "No usage yet — appears after the first session".to_owned()
}

/// Why extra accounts configured for this vendor are not used, or empty when none were ignored.
pub fn extra_accounts_note(account: &Account) -> String {
    if account.extra_accounts_ignored != EXTRA_ACCOUNTS_UNSUPPORTED {
        return String::new();
    }
    let name = vendor_display_name(&account.vendor);
    format!("{name} keeps one sign-in for this machine, so Fugue uses the account {name} is signed in to and ignores extra accounts in your config.")
}

#[cfg(test)]
#[path = "chip_tests.rs"]
mod tests;
