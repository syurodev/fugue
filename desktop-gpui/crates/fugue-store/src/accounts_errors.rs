//! Words an accounts call's failure, ported from `classifyAccountsError` in
//! `desktop/src/renderer/data/accountsActions.ts`. The wording is chosen only from the public error code
//! (or the Connect code) and the call; the host's own message never reaches a screen.

use crate::accounts_model::LoginFailure;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    List,
    Check,
    StartLogin,
    CancelLogin,
    SubmitCode,
}

/// A fixed, safe sentence for a failure code. `vendor` names the vendor of a login call, empty for none.
pub fn classify(code: &str, op: Op, vendor: &str) -> LoginFailure {
    let known = |code: &str, message: String| LoginFailure { code: code.to_owned(), message };
    match code {
        "unavailable" | "host.unavailable" => known("unavailable", "Host is unavailable. Check the connection and try again.".into()),
        "deadline_exceeded" => known("deadline_exceeded", "The request timed out. Try again.".into()),
        "permission_denied" => known("permission_denied", "Permission denied by the host.".into()),
        "invalid_argument" => known(
            "invalid_argument",
            if op == Op::SubmitCode { "Invalid code. Paste printable ASCII characters up to 1 KiB." } else { "Invalid request." }.into(),
        ),
        "failed_precondition" | "login.unsupported" => match op {
            Op::StartLogin if vendor.is_empty() => known(code, "This vendor has no CLI login command.".into()),
            Op::StartLogin => known(code, format!("{vendor} has no login command; sign in from the {vendor} app.")),
            Op::SubmitCode => known("failed_precondition", "The login is no longer accepting a code.".into()),
            _ => known("failed_precondition", "The operation could not be completed right now.".into()),
        },
        "already_exists" => known(
            "already_exists",
            if vendor.is_empty() { "A login is already running.".into() } else { format!("A login is already running for {vendor}.") },
        ),
        "not_found" => {
            known("not_found", if vendor.is_empty() { "No login is running.".into() } else { format!("No login is running for {vendor}.") })
        }
        _ => known(
            code,
            match op {
                Op::List => "Could not read accounts from the host. Try again.",
                Op::Check => "Could not check vendor accounts. Try again.",
                Op::StartLogin => "Could not start sign-in. Try again.",
                Op::CancelLogin => "Could not cancel sign-in. Try again.",
                Op::SubmitCode => "Could not submit the login code. Try again.",
            }
            .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_a_failure_from_its_code_only() {
        assert_eq!(classify("unavailable", Op::List, "").message, "Host is unavailable. Check the connection and try again.");
        assert_eq!(classify("login.unsupported", Op::StartLogin, "agy").message, "agy has no login command; sign in from the agy app.");
        assert_eq!(classify("failed_precondition", Op::SubmitCode, "claude").message, "The login is no longer accepting a code.");
        assert_eq!(classify("already_exists", Op::StartLogin, "codex").message, "A login is already running for codex.");
        assert_eq!(classify("invalid_argument", Op::SubmitCode, "claude").code, "invalid_argument");
        assert_eq!(classify("", Op::Check, "").message, "Could not check vendor accounts. Try again.");
    }
}
