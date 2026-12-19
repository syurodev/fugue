//! Words a failure of a preferences or workspace-configuration call. The wording is chosen only from the code the
//! call reduced its error to (the host's public code, else the Connect code, or one of the client's own); the
//! host's message never reaches a screen, and neither does any text of a configuration.

use fugue_hostlink::{
    CODE_CONFIG_TOO_LARGE, PREFERENCES_CONFLICT, PREFERENCES_HIGHER_SCHEMA, PREFERENCES_UNREADABLE, WORKSPACE_CONFIG_UNREADABLE,
};

use crate::failure::{classify_code, FailureCode};
use crate::workspace_config_model::Op;

/// The code the host gives a save, confirm or reject that named a configuration which has since changed.
pub const WORKSPACE_CONFIG_CHANGED: &str = "workspace.config_changed";

fn common(code: &str) -> String {
    match classify_code(code, 0).code {
        FailureCode::HostUnavailable => "The host is not reachable. Try again.".into(),
        FailureCode::VaultLocked => "Vault is locked. Unlock it and try again.".into(),
        _ => "The host refused the request.".into(),
    }
}

pub fn preferences_words(code: &str) -> String {
    match code {
        PREFERENCES_CONFLICT => "The preferences changed somewhere else. The current ones are shown; choose again.".into(),
        PREFERENCES_HIGHER_SCHEMA => "These preferences were saved by a newer version of Fugue and are left unchanged.".into(),
        PREFERENCES_UNREADABLE => "The stored preferences could not be read, so they are left unchanged.".into(),
        _ => common(code),
    }
}

/// The sentence for a failed read of the workspace list, one workspace or its effective configuration.
pub fn workspace_read_words(what: &str, code: &str) -> String {
    match code {
        WORKSPACE_CONFIG_UNREADABLE => format!("The {what} could not be shown."),
        "workspace.not_found" | "not_found" => "That workspace no longer exists.".into(),
        _ => match classify_code(code, 0).code {
            FailureCode::HostUnavailable => "The host is not reachable. Try again.".into(),
            _ => format!("Could not read the {what}."),
        },
    }
}

/// The sentence for a failed save, validation, confirm or reject.
pub fn workspace_words(op: Option<Op>, code: &str) -> String {
    match code {
        WORKSPACE_CONFIG_CHANGED => "This workspace's configuration changed somewhere else. The current one was reloaded.".into(),
        "workspace.config_invalid" => "The configuration is not valid.".into(),
        CODE_CONFIG_TOO_LARGE | "request_too_large" | "resource_exhausted" => "The configuration is too large to send.".into(),
        "workspace.not_found" | "not_found" => "That workspace no longer exists.".into(),
        "workspace.config_unconfirmed" => match op {
            Some(Op::Save) => "A pending policy change must be confirmed or rejected first.".into(),
            _ => "The host did not accept the answer.".into(),
        },
        WORKSPACE_CONFIG_UNREADABLE => "The stored configuration could not be shown.".into(),
        _ => common(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_preferences_code_has_its_sentence_and_the_rest_is_generic() {
        assert!(preferences_words(PREFERENCES_CONFLICT).contains("changed somewhere else"));
        assert!(preferences_words(PREFERENCES_HIGHER_SCHEMA).contains("newer version"));
        assert!(preferences_words(PREFERENCES_UNREADABLE).contains("could not be read"));
        assert_eq!(preferences_words("unavailable"), "The host is not reachable. Try again.");
        assert_eq!(preferences_words("vault.locked"), "Vault is locked. Unlock it and try again.");
        assert_eq!(preferences_words("anything else"), "The host refused the request.");
    }

    #[test]
    fn workspace_failures_are_worded_from_the_code_and_never_from_host_text() {
        assert!(workspace_words(Some(Op::Save), WORKSPACE_CONFIG_CHANGED).contains("reloaded"));
        assert!(workspace_words(Some(Op::Save), "workspace.config_unconfirmed").contains("confirmed or rejected"));
        assert_eq!(workspace_words(Some(Op::Confirm), "workspace.config_unconfirmed"), "The host did not accept the answer.");
        assert!(workspace_words(None, CODE_CONFIG_TOO_LARGE).contains("too large"));
        assert_eq!(workspace_words(Some(Op::Save), "unavailable"), "The host is not reachable. Try again.");
        assert_eq!(workspace_words(Some(Op::Save), ""), "The host refused the request.");
        assert_eq!(workspace_read_words("workspace", "internal"), "Could not read the workspace.");
        assert_eq!(workspace_read_words("workspace", "not_found"), "That workspace no longer exists.");
    }
}
