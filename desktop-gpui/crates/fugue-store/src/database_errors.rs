//! The words of the Database module's failures and warnings (FUG-528): short, plain, and saying what to do
//! next. This is the one place for them. The host's message is never kept, only its code.

use fugue_hostlink::{DbTestStep, DbWarningCode};

/// What was being done, for the sentence of a code that has none of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbOp {
    Read,
    Save,
    Delete,
    Duplicate,
    Password,
    Test,
    ParseUrl,
    OpenSession,
    Describe,
    Browse,
    Page,
    Count,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbFailure {
    /// The stable code, empty when there was none. Besides the host's codes: `locked`, `busy` and
    /// `unknown_setting`, which the store gives when it does not send.
    pub code: String,
    pub message: &'static str,
}

/// The sentence of a code, when it has one of its own.
fn sentence(code: &str) -> Option<&'static str> {
    Some(match code {
        "database.auth_failed" => "Could not sign in. Check the user name and password.",
        "database.password_required" => "A password is needed. Enter it, then try again.",
        "database.not_found" | "not_found" => "This is not there any more. Refresh the list.",
        "database.name_taken" => "Another connection has this name. Use a different name.",
        "database.invalid_connection" => "The host did not accept these settings. Check the fields and try again.",
        "database.invalid_url" => "Fugue cannot read this database URL. Check it and paste it again.",
        "database.file_invalid" => "A certificate or key file cannot be used. Choose the file again.",
        "database.db_not_found" => "The server has no database of this name. Check the database field.",
        "database.tls_failed" => "The secure connection failed. Check the SSL mode and the certificate files.",
        "database.timeout" | "deadline_exceeded" => "The server did not answer in time. Check the host and port, then try again.",
        "database.tunnel_failed" => "The SSH tunnel did not open. Check the SSH connection.",
        "database.unreachable" => "Could not reach the server. Check the host, the port and the network.",
        "database.query_failed" => "The server refused the request. Check what this user may see.",
        "database.session_limit" => "Too many database sessions are open. Close one, then try again.",
        "database.session_not_found" => "Session closed. Reload to open a new session.",
        "database.cursor_expired" => "Results expired after 5 minutes of inactivity. Reload to read again.",
        "database.invalid_filter" => "The filter is not valid. Check the WHERE condition and try again.",
        "database.warning_required" => "Confirm before running this on a protected connection.",
        "database.session_busy" => "Another query is still running on this session.",
        "ssh.host_key_unknown" => "The SSH server is not trusted yet. Trust its key in SSH, then try again.",
        "ssh.host_key_changed" => "The key of the SSH server changed. Check it in SSH before you connect.",
        "ssh.host_key_revoked" => "The key of the SSH server is revoked. Check it in SSH before you connect.",
        "ssh.passphrase_required" => "The SSH key needs its passphrase. Enter it, then try again.",
        "ssh.password_required" => "The SSH server needs a password. Enter it, then try again.",
        "ssh.auth_failed" => "The SSH server refused the sign-in. Check the SSH user and key.",
        "ssh.connect_failed" => "Could not reach the SSH server. Check its host, its port and the network.",
        "ssh.key_file_not_found" => "The SSH key file was not found. Check its path in SSH.",
        "ssh.key_file_invalid" => "The SSH key file is not a key Fugue can read. Choose another file in SSH.",
        "ssh.forward_limit" => "This SSH connection has too many tunnels open. Close one, then try again.",
        "ssh.not_found" => "The SSH connection this one uses is gone. Choose another one.",
        "ssh.invalid_config" => "The SSH connection is not set up right. Check its settings in SSH.",
        "failed_precondition" => "The vault is locked or the connection changed. Unlock, then try again.",
        "locked" => "The vault is locked. Unlock it, then try again.",
        "busy" => "Another change is still being saved. Wait for it, then try again.",
        "unavailable" | "host.unavailable" => "The host is not answering. Try again in a moment.",
        "invalid_argument" => "The host did not accept this input. Check it and try again.",
        "permission_denied" => "You may not do this. Check the rights of the user.",
        "canceled" => "This was stopped. Try again.",
        "unimplemented" => "Fugue cannot show this yet.",
        "unknown_setting" => "This connection has a setting this app does not know. Update Fugue.",
        _ => return None,
    })
}

pub(crate) fn failure(code: &str, op: DbOp) -> DbFailure {
    let message = sentence(code).unwrap_or(match op {
        DbOp::Read => "Could not read this. Refresh to try again.",
        DbOp::Save => "Could not save the connection. Try again.",
        DbOp::Delete => "Could not delete the connection. Try again.",
        DbOp::Duplicate => "Could not copy the connection. Try again.",
        DbOp::Password => "Could not hand over the password. Try again.",
        DbOp::Test => "Could not run the test. Try again.",
        DbOp::ParseUrl => "Could not read the URL. Try again.",
        DbOp::OpenSession => "Could not open a table session. Try again.",
        DbOp::Describe => "Could not read the table details. Reload to try again.",
        DbOp::Browse => "Could not read rows. Reload to try again.",
        DbOp::Page => "Could not load more rows. Try again.",
        DbOp::Count => "Could not count rows. Try again.",
    });
    DbFailure { code: code.to_owned(), message }
}

pub(crate) const MYSQL_UNSUPPORTED: &str = "MySQL is not supported yet.";
pub(crate) const NO_DATABASE_SET: &str = "Set a database on this connection to open its tables.";

pub(crate) fn table_failure(code: &str, op: DbOp) -> DbFailure {
    failure(code, op)
}

/// The sentence for a failed step of a test. The tunnel's own code says more than the database's when it is the
/// SSH service's or the vault's; a general one such as `unavailable` would blame the host.
pub fn database_step_failure(step: &DbTestStep) -> &'static str {
    let tunnel = step.tunnel_error_code.as_str();
    let own = (tunnel.starts_with("ssh.") || tunnel == "failed_precondition").then(|| sentence(tunnel)).flatten();
    own.unwrap_or_else(|| failure(&step.error_code, DbOp::Test).message)
}

pub fn database_warning_text(code: DbWarningCode) -> &'static str {
    match code {
        DbWarningCode::PermissionDenied => "Some objects are hidden because this user may not read them.",
        DbWarningCode::NotVisible => "Some objects are not visible to this user.",
        DbWarningCode::Truncated => "The list is cut short. There are too many to show.",
        DbWarningCode::SkippedName => "Some names cannot be shown and were left out.",
        DbWarningCode::DdlUnsupported => "The definition of some objects is not supported.",
        DbWarningCode::Unknown => "The list may be incomplete.",
    }
}

#[cfg(test)]
#[path = "database_errors_tests.rs"]
mod tests;
