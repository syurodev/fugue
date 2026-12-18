//! How a login attempt reads in the card, ported from `loginStatePresentation` and its neighbours in
//! `accountsHelpers.ts` (DA-E18).

use fugue_store::{
    LoginEntry, LOGIN_STATE_CANCELLED, LOGIN_STATE_FAILED, LOGIN_STATE_NEEDS_TERMINAL, LOGIN_STATE_STARTED, LOGIN_STATE_SUCCEEDED,
    LOGIN_STATE_TIMED_OUT, LOGIN_STATE_UNSUPPORTED, LOGIN_STATE_WAITING,
};

use crate::chip::ChipTone;
use crate::vendor::{running_login_hint, vendor_accepts_code, vendor_display_name};

pub const SIGN_IN_LABEL: &str = "Sign in";
pub const SIGN_IN_AGAIN_LABEL: &str = "Sign in again";

pub fn sign_in_button_label(login: Option<&LoginEntry>) -> &'static str {
    if login.is_some_and(|l| l.state == LOGIN_STATE_FAILED) {
        SIGN_IN_AGAIN_LABEL
    } else {
        SIGN_IN_LABEL
    }
}

/// Whether the login block is shown inside a vendor's card.
pub fn should_show_login_section(login: Option<&LoginEntry>) -> bool {
    login.is_some_and(|l| {
        l.is_active()
            || matches!(l.state.as_str(), LOGIN_STATE_FAILED | LOGIN_STATE_NEEDS_TERMINAL | LOGIN_STATE_TIMED_OUT | LOGIN_STATE_UNSUPPORTED)
    })
}

pub struct LoginPresentation {
    pub badge_text: &'static str,
    pub badge_tone: ChipTone,
    pub summary: String,
}

fn presentation(badge_text: &'static str, badge_tone: ChipTone, summary: impl Into<String>) -> LoginPresentation {
    LoginPresentation { badge_text, badge_tone, summary: summary.into() }
}

fn or_default(message: &str, fallback: impl FnOnce() -> String) -> String {
    if message.is_empty() {
        fallback()
    } else {
        message.to_owned()
    }
}

pub fn login_state_presentation(vendor: &str, login: &LoginEntry) -> LoginPresentation {
    match login.state.as_str() {
        LOGIN_STATE_STARTED | LOGIN_STATE_WAITING => {
            presentation("Login running", ChipTone::Info, or_default(&login.error_message, || running_login_hint(vendor)))
        }
        LOGIN_STATE_SUCCEEDED => presentation("Login succeeded", ChipTone::Success, "Account login verified."),
        LOGIN_STATE_CANCELLED => presentation("Cancelled", ChipTone::Neutral, "Login cancelled."),
        LOGIN_STATE_TIMED_OUT => {
            presentation("Timed out", ChipTone::Warning, "Login timed out after 15 minutes. Start a new login to try again.")
        }
        LOGIN_STATE_NEEDS_TERMINAL => presentation(
            "Needs terminal",
            ChipTone::Warning,
            "Browser callback did not finish within the 15-minute timeout. Run the command below in a terminal.",
        ),
        LOGIN_STATE_UNSUPPORTED => presentation(
            "Unsupported",
            ChipTone::Warning,
            or_default(&login.error_message, || format!("{vendor} has no login command; sign in from the {vendor} app.")),
        ),
        LOGIN_STATE_FAILED => presentation(
            "Failed",
            ChipTone::Danger,
            or_default(&login.error_message, || {
                if vendor_accepts_code(vendor) {
                    format!("{} did not accept the login.", vendor_display_name(vendor))
                } else {
                    "CLI login failed.".to_owned()
                }
            }),
        ),
        _ => presentation("unknown", ChipTone::Neutral, "Login state unknown."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(state: &str, error: &str) -> LoginEntry {
        LoginEntry {
            vendor: "claude".into(),
            login_id: "l1".into(),
            state: state.into(),
            error_message: error.into(),
            ..LoginEntry::default()
        }
    }

    #[test]
    fn words_a_failed_login_with_the_product_name() {
        assert_eq!(login_state_presentation("agy", &login(LOGIN_STATE_FAILED, "")).summary, "Antigravity did not accept the login.");
        assert_eq!(login_state_presentation("claude", &login(LOGIN_STATE_FAILED, "")).summary, "Claude did not accept the login.");
        assert_eq!(login_state_presentation("codex", &login(LOGIN_STATE_FAILED, "")).summary, "CLI login failed.");
    }

    #[test]
    fn surfaces_an_error_message_while_the_login_stays_started() {
        let started = login(LOGIN_STATE_STARTED, "A login is already running for claude.");
        assert_eq!(login_state_presentation("claude", &started).summary, "A login is already running for claude.");
        assert_eq!(login_state_presentation("claude", &login(LOGIN_STATE_WAITING, "")).badge_text, "Login running");
    }

    #[test]
    fn offers_sign_in_again_after_a_failure_and_shows_the_block_only_when_there_is_something_to_say() {
        assert_eq!(sign_in_button_label(Some(&login(LOGIN_STATE_FAILED, ""))), SIGN_IN_AGAIN_LABEL);
        assert_eq!(sign_in_button_label(None), SIGN_IN_LABEL);
        assert!(should_show_login_section(Some(&login(LOGIN_STATE_WAITING, ""))));
        assert!(should_show_login_section(Some(&login(LOGIN_STATE_NEEDS_TERMINAL, ""))));
        assert!(!should_show_login_section(Some(&login(LOGIN_STATE_SUCCEEDED, ""))));
        assert!(!should_show_login_section(Some(&login(LOGIN_STATE_CANCELLED, ""))));
        assert!(!should_show_login_section(None));
    }
}
