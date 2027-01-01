//! What stops a save or a test, and what the form only warns about. The rules and limits are the host's
//! (`core/crates/database/src/validate.rs`), so that a refusal is said at its field and not after the call.

use std::net::IpAddr;

use fugue_store::{DbAuth, DbScope, DbSshChoice, DbSslMode};

use crate::draft::{is_loopback, Draft};
use crate::fields::Field;
use crate::sending::{comment_of, lines_of, port_of};
use crate::words::normal_label;

const MAX_NAME_CHARS: usize = 100;
const MAX_HOST_BYTES: usize = 253;
const MAX_IDENT_BYTES: usize = 128;
const MAX_PATH_BYTES: usize = 4096;
const MAX_LABEL_BYTES: usize = 32;
const MAX_COMMENT_CHARS: usize = 1000;
const MAX_PATTERN_BYTES: usize = 512;
pub const MAX_FILTER_ENTRIES: usize = 64;
const MAX_SENSITIVE_ENTRIES: usize = 256;
const MAX_SECRET_BYTES: usize = 4096;

/// The form's own rule for a sensitive column; the host takes any text, so a test does not ask for it.
const THREE_PARTS: &str = "Give every line three parts: schema.table.column.";
const PASSWORD_TO_TEST: &str = "Enter the password: a test does not use the one you are removing.";

pub type Errors = Vec<(Field, &'static str)>;

pub fn error_of(errors: &Errors, field: Field) -> Option<&'static str> {
    errors.iter().find(|(at, _)| *at == field).map(|(_, text)| *text)
}

/// What the host refuses in any text: a control character or a format character such as a bidi override. The
/// ranges are Unicode's general category `Cf`.
fn host_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{AD}' | '\u{600}'..='\u{605}' | '\u{61C}' | '\u{6DD}' | '\u{70F}' | '\u{890}'..='\u{891}'
            | '\u{8E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}')
}

fn name_error(name: &str) -> Option<&'static str> {
    match name {
        "" => Some("Enter a name."),
        _ if name.chars().count() > MAX_NAME_CHARS => Some("Use at most 100 characters."),
        _ if name.chars().any(host_hidden) => Some("Remove the hidden characters."),
        _ => None,
    }
}

fn host_error(host: &str) -> Option<&'static str> {
    let taken = |c: char| c.is_ascii_alphanumeric() || ".-_:".contains(c);
    match host {
        "" => Some("Enter the host."),
        _ if host.len() > MAX_HOST_BYTES => Some("Use at most 253 characters."),
        _ if host.starts_with('-') => Some("A host name cannot start with a dash."),
        _ if !host.chars().all(taken) => Some("Use a host name or an IP address: letters, digits, dots and dashes."),
        _ if host.contains(':') && host.parse::<IpAddr>().is_err() => {
            Some("A colon is only for an IPv6 address. The port has its own field.")
        }
        _ => None,
    }
}

/// A user or a database name.
fn ident_error(text: &str) -> Option<&'static str> {
    match text {
        _ if text.len() > MAX_IDENT_BYTES => Some("Use at most 128 bytes."),
        _ if text.chars().any(host_hidden) => Some("Remove the hidden characters."),
        _ => None,
    }
}

fn label_error(label: &str) -> Option<&'static str> {
    let label = normal_label(label);
    let taken = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c);
    match label.as_str() {
        "" => Some("Choose an environment label."),
        _ if label.len() > MAX_LABEL_BYTES => Some("Use at most 32 characters."),
        _ if !label.chars().all(taken) => Some("Use letters a to z, digits, dots, dashes and underscores."),
        _ => None,
    }
}

fn comment_error(comment: &str) -> Option<&'static str> {
    let comment = comment_of(comment);
    match comment.as_str() {
        _ if comment.chars().count() > MAX_COMMENT_CHARS => Some("Use at most 1,000 characters."),
        _ if comment.chars().any(|c| !matches!(c, '\n' | '\t') && host_hidden(c)) => Some("Remove the hidden characters."),
        _ => None,
    }
}

fn path_error(path: &str) -> Option<&'static str> {
    match path {
        "" => None,
        _ if path.len() > MAX_PATH_BYTES => Some("The path is too long."),
        _ if path.chars().any(host_hidden) => Some("The path has hidden characters."),
        _ if !path.starts_with("~/") && !path.starts_with('/') => Some("Give the full path, starting with / or ~/."),
        _ => None,
    }
}

/// An entry of the schema filter or a sensitive column.
fn entry_error(entry: &str) -> Option<&'static str> {
    match entry {
        _ if entry.len() > MAX_PATTERN_BYTES => Some("An entry is longer than 512 bytes."),
        _ if entry.chars().any(host_hidden) => Some("An entry has hidden characters."),
        _ => None,
    }
}

/// The errors that stop a save, in the order the form shows the settings. `ssh` are the configurations the host
/// listed.
pub fn errors(d: &Draft, ssh: &[DbSshChoice]) -> Errors {
    let mut out = Errors::new();
    let mut check = |field, error: Option<&'static str>| out.extend(error.map(|text| (field, text)));
    check(Field::Name, name_error(d.name.trim()));
    check(Field::Host, host_error(d.host.trim()));
    check(Field::Port, port_of(&d.port).is_none().then_some("Enter a port from 1 to 65535."));
    // The host wants a user for every sign-in, also none.
    check(Field::User, d.user.trim().is_empty().then_some("Enter the user."));
    check(Field::User, ident_error(d.user.trim()));
    check(Field::Database, ident_error(d.database.trim()));
    check(Field::Comment, comment_error(&d.comment));
    check(Field::EnvLabel, label_error(&d.env_label));
    let narrow = |choice: &DbSshChoice| choice.id == d.ssh_config_id && choice.scope != DbScope::Global;
    let crossed = d.scope == DbScope::Global && !d.ssh_config_id.is_empty() && ssh.iter().any(narrow);
    check(Field::SshConfig, crossed.then_some("A global connection can use only a global SSH configuration."));
    let (ca, cert, key) = d.kept_paths();
    for (field, path) in [(Field::CaPath, ca), (Field::CertPath, cert), (Field::KeyPath, key)] {
        check(field, path_error(path));
    }
    check(Field::CertPath, (cert.is_empty() && !key.is_empty()).then_some("A client key needs its certificate."));
    check(Field::KeyPath, (key.is_empty() && !cert.is_empty()).then_some("A client certificate needs its key."));
    check(Field::Schemas, (d.schema_filter.len() > MAX_FILTER_ENTRIES).then_some(TOO_MANY_SCHEMAS));
    check(Field::Schemas, d.schema_filter.iter().find_map(|entry| entry_error(entry.trim())));
    let patterns = lines_of(&d.sensitive);
    check(Field::Sensitive, (patterns.len() > MAX_SENSITIVE_ENTRIES).then_some("Use at most 256 patterns."));
    check(Field::Sensitive, patterns.iter().find_map(|pattern| entry_error(pattern)));
    let short = patterns.iter().any(|p| p.split('.').count() != 3 || p.split('.').any(str::is_empty));
    check(Field::Sensitive, short.then_some(THREE_PARTS));
    out
}

const TOO_MANY_SCHEMAS: &str = "A connection keeps at most 64 names. Show all, then tick fewer, or use a pattern such as tmp_*.";

/// The errors that stop a test of what the form shows. A test needs no name and no label, but what the host
/// would refuse of one that is there stops it too.
pub fn test_errors(d: &Draft, ssh: &[DbSshChoice]) -> Errors {
    let missing = |field: &Field| match field {
        Field::Name => d.name.trim().is_empty(),
        Field::EnvLabel => d.env_label.trim().is_empty(),
        _ => false,
    };
    let mut out: Errors = errors(d, ssh).into_iter().filter(|(field, text)| !missing(field) && *text != THREE_PARTS).collect();
    // The host would take the stored password, which the form says is to be removed.
    let removing = d.sign_in == DbAuth::UserPassword && d.clear_password && !d.password_typed && d.held.is_none();
    if removing {
        out.push((Field::Password, PASSWORD_TO_TEST));
    }
    out
}

/// Why the host would refuse a secret of so many bytes.
pub(crate) fn secret_too_long(bytes: usize) -> Option<&'static str> {
    (bytes > MAX_SECRET_BYTES).then_some("Use at most 4,096 bytes.")
}

/// The secrets the host would refuse, by the bytes their inputs hold: said at once, and before anything is sent.
pub fn secret_errors(d: &Draft, password_bytes: usize, key_password_bytes: usize) -> Errors {
    let mut out = Errors::new();
    if let Some(why) = secret_too_long(password_bytes).filter(|_| d.sign_in == DbAuth::UserPassword) {
        out.push((Field::Password, why));
    }
    if let Some(why) = secret_too_long(key_password_bytes).filter(|_| d.takes_key_password()) {
        out.push((Field::KeyPassword, why));
    }
    out
}

/// The error said under a setting now. `left`: the field was left, or a save was asked for. An error that only
/// stops a test is said once a test was asked for, also after a save.
pub fn said(found: &Errors, stopping: &Errors, field: Field, tested: bool, left: bool) -> Option<&'static str> {
    let stopped = error_of(stopping, field).filter(|_| tested);
    stopped.or_else(|| error_of(found, field).filter(|_| left))
}

/// An error that is said at once, before the field is left or a save is asked for.
pub fn said_at_once(d: &Draft, field: Field) -> bool {
    field == Field::Schemas && d.schema_filter.len() > MAX_FILTER_ENTRIES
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
