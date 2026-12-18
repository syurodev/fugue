//! The chip cases of `AccountsSlot.test.ts`.

use fugue_store::{parse_rfc3339_ms, Account, Clock, EXTRA_ACCOUNTS_UNSUPPORTED};

use super::*;

pub(crate) fn account(overrides: impl FnOnce(&mut Account)) -> Account {
    let mut a = Account {
        vendor: "claude".into(),
        state: "ok".into(),
        login: "logged_in".into(),
        quota_known: true,
        quota_gate: 0.85,
        cli: "installed".into(),
        checked_at: "2026-12-02T10:08:00Z".into(),
        check_outcome: "ok".into(),
        ..Account::default()
    };
    overrides(&mut a);
    a
}

fn now() -> Clock {
    Clock::at(parse_rfc3339_ms("2026-12-02T10:10:00Z").unwrap_or_default())
}

#[test]
fn enforces_strict_chip_precedence() {
    // Not installed beats needs_login and a failed check, and never offers Sign in.
    let c = account_login_chip(
        &account(|a| {
            a.cli = "not_installed".into();
            a.state = "needs_login".into();
            a.check_failed = true;
        }),
        &now(),
        false,
        false,
    );
    assert_eq!(c.text, CHIP_NOT_INSTALLED);
    assert!(!c.sign_in && !c.retry);
    assert!(c.hint.contains("not found on PATH"));

    // Needs sign-in beats paused and a failed check, and offers Sign in.
    let c = account_login_chip(
        &account(|a| {
            a.state = "needs_login".into();
            a.paused_until = "2026-12-02T11:45:00Z".into();
            a.check_failed = true;
        }),
        &now(),
        false,
        false,
    );
    assert_eq!((c.text.as_str(), c.tone, c.sign_in), (CHIP_NEEDS_SIGN_IN, ChipTone::Danger, true));

    // Paused beats checking.
    let c = account_login_chip(
        &account(|a| {
            a.state = "paused".into();
            a.paused_until = "2026-12-02T11:45:00Z".into();
            a.checked_at = String::new();
        }),
        &now(),
        true,
        false,
    );
    assert_eq!((c.text.as_str(), c.tone, c.sign_in), ("Paused · 1h35m", ChipTone::Warning, false));

    // Checking holds before the first check finishes.
    let c = account_login_chip(
        &account(|a| {
            a.cli = "unknown".into();
            a.state = "unknown".into();
            a.checked_at = String::new();
        }),
        &now(),
        true,
        false,
    );
    assert_eq!(c.text, CHIP_CHECKING);
    assert!(c.busy);

    // A timed out check names the 10 s bound, the last known login with its age, and offers Retry.
    let c = account_login_chip(
        &account(|a| {
            a.vendor = "codex".into();
            a.state = "unknown".into();
            a.checked_at = "2026-12-02T10:05:00Z".into();
            a.check_failed = true;
            a.check_outcome = "timed_out".into();
        }),
        &now(),
        false,
        false,
    );
    assert_eq!(c.text, CHIP_COULDNT_CHECK);
    assert!(c.retry && !c.sign_in);
    assert_eq!(c.hint, "The codex CLI did not answer within 10s. Last known: signed in (5m ago).");

    // A generic failed check with an unknown login.
    let c = account_login_chip(
        &account(|a| {
            a.vendor = "agy".into();
            a.state = "unknown".into();
            a.login = "unknown".into();
            a.checked_at = String::new();
            a.check_failed = true;
            a.check_outcome = "failed".into();
        }),
        &now(),
        false,
        false,
    );
    assert_eq!(c.hint, "Couldn't read agy's sign-in status. Last known: not known.");

    let c = account_login_chip(&account(|_| {}), &now(), false, false);
    assert_eq!((c.text.as_str(), c.tone, c.check_icon), (CHIP_SIGNED_IN, ChipTone::Success, true));
}

#[test]
fn words_the_checked_label() {
    assert_eq!(checked_label(&account(|_| {}), now().now_ms), "checked 2m ago");
    assert_eq!(checked_label(&account(|a| a.check_failed = true), now().now_ms), "");
}

#[test]
fn words_the_empty_quota_note_per_vendor_and_state() {
    let quota = |vendor: &str, known: bool, state: &str| {
        account(|a| {
            a.vendor = vendor.into();
            a.quota_known = known;
            a.state = state.into();
        })
    };
    assert_eq!(empty_quota_message(&quota("claude", true, "ok")), "No usage yet — appears after the first session");
    assert_eq!(empty_quota_message(&quota("agy", false, "ok")), "Quota usage isn't reported by Antigravity.");
    assert_eq!(empty_quota_message(&quota("claude", false, "ok")), "Quota usage isn't reported by Claude.");
    assert_eq!(empty_quota_message(&quota("agy", true, "ok")), "No quota reported for this account.");
    // A signed-out agy account has no quota line at all.
    assert_eq!(empty_quota_message(&quota("agy", true, "needs_login")), "");
}

#[test]
fn says_why_extra_accounts_are_ignored_and_only_then() {
    let note = "Antigravity keeps one sign-in for this machine, so Fugue uses the account Antigravity is signed in to and ignores extra accounts in your config.";
    let with = |flag: &str| {
        account(|a| {
            a.vendor = "agy".into();
            a.extra_accounts_ignored = flag.into();
        })
    };
    assert_eq!(extra_accounts_note(&with(EXTRA_ACCOUNTS_UNSUPPORTED)), note);
    assert_eq!(extra_accounts_note(&with("")), "");
    assert_eq!(extra_accounts_note(&with("something_else")), "");
}
