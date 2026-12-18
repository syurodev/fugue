//! What the pane says about each vendor, ported from `accountsHelpers.ts`: product names, which vendors
//! take a pasted code, and the sign-in wording.

const MINUTES_15: &str = "15m timeout";

/// Product names for the vendor ids the host reports; an id not listed here shows as sent.
pub fn vendor_display_name(vendor: &str) -> &str {
    match vendor {
        "claude" => "Claude",
        "codex" => "Codex",
        "agy" => "Antigravity",
        other => other,
    }
}

/// Vendors whose CLI login takes a pasted code on stdin (the host's AcceptsCode): claude and agy.
pub fn vendor_accepts_code(vendor: &str) -> bool {
    matches!(vendor, "claude" | "agy")
}

pub fn login_code_guidance(vendor: &str) -> String {
    if vendor == "agy" {
        return "Open the Google sign-in link, sign in, then paste the code, or the full address of the page you land on, here.".to_owned();
    }
    format!("Finish in the browser window {} opened; if the page shows a code, paste it here.", vendor_display_name(vendor))
}

/// Antigravity keeps its sign-in in the system keyring, so signing in here is the whole computer's sign-in.
pub fn login_scope_note(vendor: &str) -> &'static str {
    if vendor == "agy" {
        "Antigravity keeps its sign-in in your system keyring: this signs in the whole computer, not one Fugue account."
    } else {
        ""
    }
}

pub const LOGIN_FALLBACK_URL_LABEL: &str = "Open sign-in page (shows a code to paste here)";

/// Label of the explicit-click sign-in link button.
pub fn login_link_label(vendor: &str) -> &'static str {
    if vendor == "agy" {
        "Open Google sign-in page"
    } else if vendor_accepts_code(vendor) {
        LOGIN_FALLBACK_URL_LABEL
    } else {
        "Open sign-in page"
    }
}

pub fn login_code_sent_label(vendor: &str) -> String {
    format!("Code sent, waiting for {}", vendor_display_name(vendor))
}

pub fn terminal_login_command(vendor: &str) -> String {
    match vendor {
        "claude" => "claude auth login".to_owned(),
        "agy" => "agy acp --login".to_owned(),
        other => format!("{other} login"),
    }
}

pub(crate) fn running_login_hint(vendor: &str) -> String {
    match vendor {
        "codex" => format!("Codex device flow (--device-auth, {MINUTES_15}). One login per vendor."),
        "claude" => format!("Claude browser login ({MINUTES_15}). One login per vendor."),
        "agy" => format!("Antigravity Google sign-in ({MINUTES_15}). One login per vendor."),
        _ => format!("CLI login in progress ({MINUTES_15}). One login per vendor."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_takes_a_pasted_code_like_claude_and_names_the_machine_wide_sign_in() {
        assert!(vendor_accepts_code("agy"));
        assert!(vendor_accepts_code("claude"));
        assert!(!vendor_accepts_code("codex"));
        assert_eq!(login_scope_note("claude"), "");
        assert!(login_scope_note("agy").contains("the whole computer, not one Fugue account"));
        assert_eq!(terminal_login_command("agy"), "agy acp --login");
        assert_eq!(terminal_login_command("claude"), "claude auth login");
        assert_eq!(terminal_login_command("codex"), "codex login");
        assert_eq!(login_link_label("agy"), "Open Google sign-in page");
        assert_eq!(login_link_label("claude"), LOGIN_FALLBACK_URL_LABEL);
        assert_eq!(login_link_label("codex"), "Open sign-in page");
        assert_eq!(login_code_sent_label("agy"), "Code sent, waiting for Antigravity");
        assert!(!login_code_guidance("agy").contains("Claude"));
    }

    #[test]
    fn maps_vendor_ids_to_product_names_and_leaves_an_unknown_id_as_sent() {
        assert_eq!(vendor_display_name("claude"), "Claude");
        assert_eq!(vendor_display_name("codex"), "Codex");
        assert_eq!(vendor_display_name("agy"), "Antigravity");
        assert_eq!(vendor_display_name("other"), "other");
    }
}
