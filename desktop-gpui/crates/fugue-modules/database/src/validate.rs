//! What stops a save or a test, and what the form only warns about. The limits are the host's.

use fugue_store::{DbAuth, DbScope, DbSshChoice, DbSslMode};

use crate::draft::{is_loopback, Draft};
use crate::fields::Field;
use crate::sending::{lines_of, port_of};
use crate::words::{normal_label, MAX_LABEL_CHARS};

const MAX_NAME_CHARS: usize = 100;
const MAX_HOST_BYTES: usize = 253;
const MAX_PATH_BYTES: usize = 4096;
const MAX_COMMENT_BYTES: usize = 1000;
pub const MAX_FILTER_ENTRIES: usize = 64;
const MAX_SENSITIVE_ENTRIES: usize = 256;

pub type Errors = Vec<(Field, &'static str)>;

pub fn error_of(errors: &Errors, field: Field) -> Option<&'static str> {
    errors.iter().find(|(at, _)| *at == field).map(|(_, text)| *text)
}

/// Whether an error of this setting stops a test too. A test needs no name and no label.
pub fn stops_test(field: Field) -> bool {
    !matches!(field, Field::Name | Field::EnvLabel | Field::Comment | Field::Scope | Field::Schemas | Field::Sensitive)
}

fn host_error(host: &str) -> Option<&'static str> {
    let odd = |c: char| c.is_whitespace() || c.is_control() || "/@?#".contains(c);
    match host {
        "" => Some("Enter the host."),
        _ if host.len() > MAX_HOST_BYTES || host.contains(odd) => Some("Enter a host name or an IP address, with no path or user."),
        _ => None,
    }
}

fn label_error(label: &str) -> Option<&'static str> {
    let label = normal_label(label);
    match label.as_str() {
        "" => Some("Choose an environment label."),
        _ if label.chars().count() > MAX_LABEL_CHARS => Some("Use at most 32 characters."),
        _ if label.chars().any(ui_kit::is_hidden_char) => Some("Use letters, digits and punctuation only."),
        _ => None,
    }
}

/// The errors of a draft, in the order the form shows the settings. `ssh` are the configurations the host listed.
pub fn errors(d: &Draft, ssh: &[DbSshChoice]) -> Errors {
    let mut out = Errors::new();
    let mut check = |field, error: Option<&'static str>| out.extend(error.map(|text| (field, text)));
    let name = d.name.trim();
    check(Field::Name, name.is_empty().then_some("Enter a name."));
    check(Field::Name, (name.chars().count() > MAX_NAME_CHARS).then_some("Use at most 100 characters."));
    check(Field::Host, host_error(d.host.trim()));
    check(Field::Port, port_of(&d.port).is_none().then_some("Enter a port from 1 to 65535."));
    let user_missing = d.sign_in == DbAuth::UserPassword && d.user.trim().is_empty();
    check(Field::User, user_missing.then_some("Enter the user."));
    check(Field::Comment, (d.comment.len() > MAX_COMMENT_BYTES).then_some("Use a shorter comment."));
    check(Field::EnvLabel, label_error(&d.env_label));
    let narrow = |choice: &DbSshChoice| choice.id == d.ssh_config_id && choice.scope != DbScope::Global;
    let crossed = d.scope == DbScope::Global && !d.ssh_config_id.is_empty() && ssh.iter().any(narrow);
    check(Field::SshConfig, crossed.then_some("A global connection can use only a global SSH configuration."));
    for (field, path) in [(Field::CaPath, &d.ca_path), (Field::CertPath, &d.cert_path), (Field::KeyPath, &d.key_path)] {
        check(field, (path.len() > MAX_PATH_BYTES).then_some("The path is too long."));
    }
    check(Field::CertPath, (d.cert_path.is_empty() && !d.key_path.is_empty()).then_some("A client key needs its certificate."));
    check(Field::KeyPath, (d.key_path.is_empty() && !d.cert_path.is_empty()).then_some("A client certificate needs its key."));
    check(Field::Schemas, (d.schema_filter.len() > MAX_FILTER_ENTRIES).then_some("Keep at most 64 entries."));
    let patterns = lines_of(&d.sensitive);
    check(Field::Sensitive, (patterns.len() > MAX_SENSITIVE_ENTRIES).then_some("Use at most 256 patterns."));
    let short = patterns.iter().any(|p| p.split('.').count() != 3 || p.split('.').any(str::is_empty));
    check(Field::Sensitive, short.then_some("Write each line as schema.table.column, with * for any run of characters."));
    out
}

/// What the form says without refusing anything.
pub fn warnings(d: &Draft) -> Vec<&'static str> {
    let mut out = Vec::new();
    let tunnel = !d.ssh_config_id.is_empty();
    if d.sign_in == DbAuth::NoAuth && tunnel {
        out.push(
            "No sign-in behind an SSH tunnel: any process on this machine can reach the tunnel's port. Require a user and \
             password on the database.",
        );
    }
    let away = !d.host.trim().is_empty() && (tunnel || !is_loopback(&d.host));
    if d.ssl_mode == DbSslMode::Disable && away {
        out.push("SSL is off for a server that is not on this machine: the connection is not encrypted.");
    }
    out
}

#[cfg(test)]
#[path = "validate_tests.rs"]
mod tests;
