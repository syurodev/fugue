//! Words a vault or secret call's failure, ported from `vaultFailureMessage` and `classifyVaultError` in
//! `desktop/src/renderer/data/vaultActions.ts` and `modules/vault/vaultHelpers.ts`. The wording is chosen only
//! from the public error code (or the Connect code) and the call; the host's own message never reaches a
//! screen. The codes every screen shares go through `failure.rs`; the vault's own are listed here.

use crate::failure::{classify_code, FailureCode};
use crate::vault_model::Op;

/// A fixed, safe sentence for a failure of `op`. The client does not restate the host's rules: where the host
/// refused the input, the sentence says it did and not why.
pub fn words(op: Op, code: &str, retry_after_seconds: u64) -> String {
    match code {
        "vault.invalid_passphrase" => return "Invalid passphrase or recovery key.".into(),
        "vault.not_configured" => return "Vault is not configured yet.".into(),
        "vault.already_configured" => return "Vault is already configured.".into(),
        "secrets.invalid_name" => return "The host does not accept this name.".into(),
        "secrets.value_too_large" => return "The host does not accept a value this large.".into(),
        "secrets.limit_exceeded" => return "The secret store is full.".into(),
        "not_found" | "secrets.not_found" if op == Op::DeleteSecret => return "That secret is already gone.".into(),
        "request_too_large" => return "Too long. The host does not accept this much text.".into(),
        "invalid_argument" => {
            return match op {
                Op::Setup => "The host did not accept this passphrase. Choose a longer one.",
                Op::PutSecret => "The host did not accept this secret. Check the name and the value.",
                _ => "The host did not accept the request.",
            }
            .into()
        }
        _ => {}
    }
    let failure = classify_code(code, retry_after_seconds);
    match failure.code {
        FailureCode::VaultRateLimited if failure.retry_after_seconds > 0 => {
            format!("Too many attempts. Wait {}s before retrying.", failure.retry_after_seconds)
        }
        FailureCode::VaultRateLimited => "Too many attempts. Wait before retrying.".into(),
        FailureCode::VaultLocked => "Vault is locked. Unlock it and try again.".into(),
        FailureCode::HostUnavailable => "The host is not reachable. Try again.".into(),
        _ => "The host refused the request.".into(),
    }
}

/// The sentence for a failed read of the vault status or the secret list.
pub fn read_words(what: &str, code: &str) -> String {
    match classify_code(code, 0).code {
        FailureCode::HostUnavailable => "The host is not reachable. Try again.".into(),
        _ => format!("Could not read the {what}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_vault_code_has_its_sentence() {
        assert_eq!(words(Op::Unlock, "vault.invalid_passphrase", 0), "Invalid passphrase or recovery key.");
        assert_eq!(words(Op::Unlock, "vault.rate_limited", 30), "Too many attempts. Wait 30s before retrying.");
        assert_eq!(words(Op::Unlock, "vault.rate_limited", 0), "Too many attempts. Wait before retrying.");
        assert_eq!(words(Op::Setup, "vault.already_configured", 0), "Vault is already configured.");
        assert_eq!(words(Op::Unlock, "vault.not_configured", 0), "Vault is not configured yet.");
        assert_eq!(words(Op::PutSecret, "vault.locked", 0), "Vault is locked. Unlock it and try again.");
        assert_eq!(words(Op::Lock, "unavailable", 0), "The host is not reachable. Try again.");
        assert_eq!(words(Op::Lock, "host.unavailable", 0), "The host is not reachable. Try again.");
        assert_eq!(words(Op::Lock, "", 0), "The host refused the request.");
    }

    #[test]
    fn a_refused_input_says_so_and_not_why() {
        let setup = words(Op::Setup, "invalid_argument", 0);
        assert!(setup.contains("did not accept this passphrase") && !setup.contains('8'));
        assert!(words(Op::PutSecret, "invalid_argument", 0).contains("did not accept this secret"));
        assert!(words(Op::PutSecret, "secrets.invalid_name", 0).contains("name"));
        assert_eq!(words(Op::DeleteSecret, "not_found", 0), "That secret is already gone.");
    }

    #[test]
    fn a_request_over_its_cap_says_too_long_not_choose_longer() {
        let words = words(Op::Setup, "request_too_large", 0);
        assert!(words.starts_with("Too long"));
        assert!(!words.contains("longer"));
    }

    #[test]
    fn a_failed_read_is_worded_from_its_code() {
        assert_eq!(read_words("vault status", "unavailable"), "The host is not reachable. Try again.");
        assert_eq!(read_words("secret list", "internal"), "Could not read the secret list.");
    }
}
