//! The host's errors as the failures a screen shows, ported from `desktop/src/renderer/data/failureModel.ts`
//! (`classifyHostError`). The mapping reads only the host's public error code, its `retry_after_seconds`
//! and the Connect status code, never the host's message, so nothing the host redacted can reach a screen.
//! It carries no wording: a view picks its title and text for each `FailureCode` and its label for each
//! `FailureAction`.

use fugue_hostlink::{HostError, LinkError};

/// How loud a failure is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warning,
    Danger,
}

/// Which failure a view words. Several public codes can map to one (`vendor.vault_locked` is `VaultLocked`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureCode {
    HostUnavailable,
    HostIncompatible,
    HostDataDirInUse,
    HostStoreUnsupported,
    VaultLocked,
    VaultRateLimited,
    VendorNotInstalled,
    VendorNeedsLogin,
    VendorCapacity,
    VendorSessionState,
    AccountPaused,
    SessionDetached,
    TaskUnknown,
    BudgetExceeded,
    RateLimited,
    Failed,
}

/// What the user can do about it, when something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureAction {
    Retry,
    OpenAccounts,
    OpenVault,
    ResumeSession,
    CloseSession,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: FailureCode,
    pub tone: Tone,
    /// The wait the host asked for, 0 when it gave none or the failure has no wait.
    pub retry_after_seconds: u64,
    pub action: Option<FailureAction>,
}

impl Failure {
    const fn new(code: FailureCode, tone: Tone, retry_after_seconds: u64, action: Option<FailureAction>) -> Self {
        Self { code, tone, retry_after_seconds, action }
    }
}

/// The failure for a host error: the public code first, then the Connect status code, else `Failed`.
pub fn classify_host_error(error: &HostError) -> Failure {
    classify_codes(error.public_code(), &error.code, error.retry_after_seconds())
}

/// The failure for a code a call reduced its error to: the host's public code, else the Connect status code
/// (the form `RpcFailure` and `VaultFailure` keep), with the wait the host asked for.
pub fn classify_code(code: &str, retry_after_seconds: u64) -> Failure {
    classify_codes(Some(code), code, retry_after_seconds)
}

fn classify_codes(public: Option<&str>, connect: &str, wait: u64) -> Failure {
    use FailureAction::{OpenAccounts, OpenVault, ResumeSession, Retry};
    use FailureCode as C;
    use Tone::{Danger, Warning};
    if let Some(code) = public {
        let known = match code {
            "host.unavailable" => Some(Failure::new(C::HostUnavailable, Danger, wait, Some(Retry))),
            "host.incompatible" | "unsupported_version" => Some(Failure::new(C::HostIncompatible, Danger, 0, None)),
            "host.data_dir_in_use" => Some(Failure::new(C::HostDataDirInUse, Danger, 0, None)),
            "host.store_unsupported" => Some(Failure::new(C::HostStoreUnsupported, Danger, 0, None)),
            "vault.locked" | "vendor.vault_locked" => Some(Failure::new(C::VaultLocked, Warning, 0, Some(OpenVault))),
            "vault.rate_limited" => Some(Failure::new(C::VaultRateLimited, Warning, wait, None)),
            "vendor.not_installed" => Some(Failure::new(C::VendorNotInstalled, Danger, 0, None)),
            "vendor.needs_login" | "vendor.logged_out" => Some(Failure::new(C::VendorNeedsLogin, Warning, 0, Some(OpenAccounts))),
            "vendor.capacity" => Some(Failure::new(C::VendorCapacity, Warning, wait, Some(Retry))),
            "vendor.session_state" => Some(Failure::new(C::VendorSessionState, Warning, 0, None)),
            "account.paused" => Some(Failure::new(C::AccountPaused, Warning, wait, Some(OpenAccounts))),
            "session.detached" => Some(Failure::new(C::SessionDetached, Warning, 0, Some(ResumeSession))),
            "task.unknown" => Some(Failure::new(C::TaskUnknown, Warning, 0, None)),
            "budget.exceeded" => Some(Failure::new(C::BudgetExceeded, Warning, 0, None)),
            "rate_limited" => Some(Failure::new(C::RateLimited, Warning, wait, Some(Retry))),
            _ => None,
        };
        if let Some(failure) = known {
            return failure;
        }
    }
    match connect {
        "unavailable" | "deadline_exceeded" => Failure::new(C::HostUnavailable, Danger, wait, Some(Retry)),
        "resource_exhausted" => Failure::new(C::RateLimited, Warning, wait, Some(Retry)),
        "unauthenticated" => Failure::new(C::VendorNeedsLogin, Warning, 0, Some(OpenAccounts)),
        _ => Failure::new(C::Failed, Danger, wait, Some(Retry)),
    }
}

/// The failure for any link error. A lost or absent host is `HostUnavailable`, a version the app cannot
/// speak is `HostIncompatible`, and what the link refused to send or could not read is `Failed`.
pub fn classify_link_error(error: &LinkError) -> Failure {
    match error {
        LinkError::Refused(host) => classify_host_error(host),
        LinkError::NotRunning | LinkError::Unavailable => {
            Failure::new(FailureCode::HostUnavailable, Tone::Danger, 0, Some(FailureAction::Retry))
        }
        LinkError::VersionMismatch { .. } => Failure::new(FailureCode::HostIncompatible, Tone::Danger, 0, None),
        LinkError::Untrusted(_)
        | LinkError::NotAllowed(_)
        | LinkError::RequestTooLarge(_)
        | LinkError::Protocol(_)
        | LinkError::Discovery(_) => Failure::new(FailureCode::Failed, Tone::Danger, 0, Some(FailureAction::Retry)),
    }
}

#[cfg(test)]
mod tests {
    use fugue_hostlink::pb::host::ErrorDetail;

    use super::*;

    fn with_public_code(public: &str, connect: &str, retry_after: i64) -> HostError {
        HostError {
            code: connect.into(),
            detail: Some(ErrorDetail { code: public.into(), retry_after_seconds: retry_after, ..Default::default() }),
        }
    }

    fn bare(connect: &str) -> HostError {
        HostError { code: connect.into(), detail: None }
    }

    #[test]
    fn every_public_code_maps_to_its_failure() {
        use FailureCode as C;
        let cases = [
            ("host.unavailable", C::HostUnavailable),
            ("host.incompatible", C::HostIncompatible),
            ("unsupported_version", C::HostIncompatible),
            ("host.data_dir_in_use", C::HostDataDirInUse),
            ("host.store_unsupported", C::HostStoreUnsupported),
            ("vault.locked", C::VaultLocked),
            ("vendor.vault_locked", C::VaultLocked),
            ("vendor.not_installed", C::VendorNotInstalled),
            ("vendor.needs_login", C::VendorNeedsLogin),
            ("vendor.logged_out", C::VendorNeedsLogin),
            ("vendor.capacity", C::VendorCapacity),
            ("vendor.session_state", C::VendorSessionState),
            ("account.paused", C::AccountPaused),
            ("session.detached", C::SessionDetached),
            ("task.unknown", C::TaskUnknown),
            ("budget.exceeded", C::BudgetExceeded),
            ("rate_limited", C::RateLimited),
            ("vault.rate_limited", C::VaultRateLimited),
        ];
        for (public, want) in cases {
            assert_eq!(classify_host_error(&with_public_code(public, "failed_precondition", 15)).code, want, "{public}");
        }
    }

    #[test]
    fn the_retry_wait_is_kept_where_a_wait_makes_sense_and_zero_elsewhere() {
        let rate = classify_host_error(&with_public_code("rate_limited", "resource_exhausted", 42));
        assert_eq!((rate.code, rate.retry_after_seconds), (FailureCode::RateLimited, 42));
        let vault = classify_host_error(&with_public_code("vault.rate_limited", "resource_exhausted", 1));
        assert_eq!((vault.code, vault.retry_after_seconds), (FailureCode::VaultRateLimited, 1));
        assert_eq!(classify_host_error(&with_public_code("vault.locked", "failed_precondition", 9)).retry_after_seconds, 0);
        assert_eq!(classify_host_error(&with_public_code("rate_limited", "resource_exhausted", -5)).retry_after_seconds, 0);
    }

    #[test]
    fn tone_and_action_follow_the_table() {
        let locked = classify_host_error(&with_public_code("vault.locked", "failed_precondition", 0));
        assert_eq!((locked.tone, locked.action), (Tone::Warning, Some(FailureAction::OpenVault)));
        let detached = classify_host_error(&with_public_code("session.detached", "failed_precondition", 0));
        assert_eq!(detached.action, Some(FailureAction::ResumeSession));
        let incompatible = classify_host_error(&with_public_code("host.incompatible", "failed_precondition", 0));
        assert_eq!((incompatible.tone, incompatible.action), (Tone::Danger, None));
        let paused = classify_host_error(&with_public_code("account.paused", "failed_precondition", 7));
        assert_eq!((paused.action, paused.retry_after_seconds), (Some(FailureAction::OpenAccounts), 7));
    }

    #[test]
    fn the_connect_status_code_decides_when_there_is_no_public_code() {
        assert_eq!(classify_host_error(&bare("unavailable")).code, FailureCode::HostUnavailable);
        assert_eq!(classify_host_error(&bare("deadline_exceeded")).code, FailureCode::HostUnavailable);
        assert_eq!(classify_host_error(&bare("resource_exhausted")).code, FailureCode::RateLimited);
        assert_eq!(classify_host_error(&bare("unauthenticated")).code, FailureCode::VendorNeedsLogin);
        assert_eq!(classify_host_error(&bare("internal")).code, FailureCode::Failed);
    }

    #[test]
    fn an_unknown_public_code_falls_back_to_the_status_code() {
        let unknown = classify_host_error(&with_public_code("some.future_code", "resource_exhausted", 3));
        assert_eq!((unknown.code, unknown.retry_after_seconds), (FailureCode::RateLimited, 3));
    }

    #[test]
    fn a_reduced_code_maps_like_the_host_error_it_came_from() {
        assert_eq!(classify_code("vault.locked", 0).code, FailureCode::VaultLocked);
        let limited = classify_code("vault.rate_limited", 12);
        assert_eq!((limited.code, limited.retry_after_seconds), (FailureCode::VaultRateLimited, 12));
        assert_eq!(classify_code("unavailable", 0).code, FailureCode::HostUnavailable);
        assert_eq!(classify_code("", 0).code, FailureCode::Failed);
        assert_eq!(classify_code("invalid_argument", 0).code, FailureCode::Failed);
    }

    #[test]
    fn link_errors_map_without_a_host_answer() {
        assert_eq!(classify_link_error(&LinkError::Unavailable).code, FailureCode::HostUnavailable);
        assert_eq!(classify_link_error(&LinkError::NotRunning).code, FailureCode::HostUnavailable);
        assert_eq!(
            classify_link_error(&LinkError::VersionMismatch { host_versions: vec!["v2".into()] }).code,
            FailureCode::HostIncompatible
        );
        assert_eq!(classify_link_error(&LinkError::NotAllowed("x".into())).code, FailureCode::Failed);
        assert_eq!(
            classify_link_error(&LinkError::Refused(Box::new(with_public_code("vault.locked", "failed_precondition", 0)))).code,
            FailureCode::VaultLocked
        );
    }
}
