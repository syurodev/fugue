//! The rules of a connection record, the ones of Go's `validate.go` in the same order.

use std::net::IpAddr;
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use unicode_general_category::{get_general_category, GeneralCategory};

use crate::model::{
    Connection, Draft, Scope, ScopeKind, SslChoice, SslMode, MAX_COMMENT_CHARS, MAX_FILTER_ENTRIES, MAX_HOST_BYTES, MAX_IDENT_BYTES,
    MAX_LABEL_BYTES, MAX_NAME_CHARS, MAX_PATH_BYTES, MAX_PATTERN_BYTES, MAX_SCOPE_ID_BYTES, MAX_SENSITIVE_ENTRIES,
};

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::new(Code::DatabaseInvalidConnection, message)
}

/// `localhost` or a loopback address. It decides the default SSL mode and MySQL RSA key fetch.
pub(crate) fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|address| match address {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(v6.is_loopback(), |v4| v4.is_loopback()),
        })
}

/// The SSL mode a save takes when the draft names none.
pub fn default_ssl_mode(host: &str) -> SslMode {
    if is_loopback_host(host) {
        SslMode::Disable
    } else {
        SslMode::Require
    }
}

/// A control character or a format character such as a bidi override.
pub(crate) fn hidden(c: char) -> bool {
    c.is_control() || get_general_category(c) == GeneralCategory::Format
}

/// Lower case one character for one, as Go's `strings.ToLower`.
pub(crate) fn lower(text: &str) -> String {
    text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

fn validate_text(what: &str, text: &str, max_chars: usize, multiline: bool) -> Result<(), Error> {
    if text.chars().count() > max_chars {
        return Err(invalid(format!("{what} must be valid UTF-8 of at most {max_chars} characters")));
    }
    if text.chars().any(|c| !(multiline && matches!(c, '\n' | '\t')) && hidden(c)) {
        return Err(invalid(format!("{what} must not contain control or format characters")));
    }
    Ok(())
}

/// A connection name: 1 to 100 printable characters, no space at either end.
pub fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty() {
        return Err(invalid("name must not be empty"));
    }
    validate_text("name", name, MAX_NAME_CHARS, false)?;
    if name != name.trim() {
        return Err(invalid("name must not start or end with a space"));
    }
    Ok(())
}

/// A host name or an address: letters, digits and `. - _ :`, no leading `-`.
pub fn validate_host(host: &str) -> Result<(), Error> {
    if host.is_empty() || host.len() > MAX_HOST_BYTES {
        return Err(invalid("host must be 1..253 characters"));
    }
    if host.starts_with('-') {
        return Err(invalid("host must not start with '-'"));
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')) {
        return Err(invalid("host may contain letters, digits and . - _ : only"));
    }
    if host.contains(':') && host.parse::<IpAddr>().is_err() {
        return Err(invalid("host with ':' must be an IPv6 address"));
    }
    Ok(())
}

fn validate_ident(what: &str, text: &str, required: bool) -> Result<(), Error> {
    if text.is_empty() {
        return if required { Err(invalid(format!("{what} must not be empty"))) } else { Ok(()) };
    }
    if text.len() > MAX_IDENT_BYTES {
        return Err(invalid(format!("{what} must be at most 128 bytes")));
    }
    validate_text(what, text, MAX_IDENT_BYTES, false)
}

/// The database name of a connection, which may be left empty.
pub fn validate_database(name: &str) -> Result<(), Error> {
    validate_ident("database", name, false)
}

/// The user of a connection.
pub fn validate_user(user: &str) -> Result<(), Error> {
    validate_ident("user", user, true)
}

/// The comment of a connection.
pub fn validate_comment(comment: &str) -> Result<(), Error> {
    validate_text("comment", comment, MAX_COMMENT_CHARS, true)
}

/// A client certificate and its key: both paths or neither.
pub fn validate_client_pair(cert_path: &str, key_path: &str) -> Result<(), Error> {
    if cert_path.is_empty() != key_path.is_empty() {
        return Err(invalid("a client certificate and a client key must be given together"));
    }
    Ok(())
}

/// Whether a connection of this scope may use an SSH configuration of that one.
pub fn ssh_scope_fits(connection: ScopeKind, config: ScopeKind) -> bool {
    connection != ScopeKind::Global || config == ScopeKind::Global
}

/// A certificate or key path: absolute, or starting with `~/`.
pub fn validate_path(what: &str, path: &str) -> Result<(), Error> {
    if path.is_empty() {
        return Ok(());
    }
    if path.len() > MAX_PATH_BYTES || path.chars().any(hidden) {
        return Err(invalid(format!("{what} must be a valid path of at most 4096 bytes")));
    }
    if !path.starts_with("~/") && !path.starts_with('/') {
        return Err(invalid(format!("{what} must be absolute or start with ~/")));
    }
    Ok(())
}

fn validate_scope(kind: Option<ScopeKind>, workspace_id: &str) -> Result<Scope, Error> {
    match kind {
        Some(ScopeKind::Global) if !workspace_id.is_empty() => return Err(invalid("a global connection has no workspace id")),
        Some(ScopeKind::Workspace)
            if workspace_id.is_empty() || workspace_id.len() > MAX_SCOPE_ID_BYTES || workspace_id.chars().any(hidden) =>
        {
            return Err(invalid("a workspace connection needs a workspace id of at most 128 bytes"));
        }
        _ => {}
    }
    let kind = kind.ok_or_else(|| invalid("scope must be global or workspace"))?;
    Ok(Scope { kind, workspace_id: workspace_id.to_owned() })
}

/// The stored form of the environment label: trimmed, lower case, 1 to 32 of `a-z 0-9 . _ -`.
/// It is required: a new connection has no default.
fn normalize_label(label: &str) -> Result<String, Error> {
    let label = lower(label.trim());
    if label.is_empty() {
        return Err(invalid("an environment label is required"));
    }
    if label.len() > MAX_LABEL_BYTES {
        return Err(invalid("environment label must be at most 32 characters"));
    }
    if !label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')) {
        return Err(invalid("environment label may contain letters, digits and . _ - only"));
    }
    Ok(label)
}

fn valid_color(color: &str) -> bool {
    color.is_empty() || color.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn validate_list(what: &str, list: &[String], max_entries: usize) -> Result<(), Error> {
    if list.len() > max_entries {
        return Err(invalid(format!("{what} has too many entries")));
    }
    for entry in list {
        if entry.is_empty() || entry.len() > MAX_PATTERN_BYTES {
            return Err(invalid(format!("{what} entries must be 1..512 bytes")));
        }
        validate_text(&format!("{what} entry"), entry, MAX_PATTERN_BYTES, false)?;
    }
    Ok(())
}

/// Checks every field the caller controls and gives the stored form: the default port, the
/// default SSL mode, a lower-case label. Identity and times are the store's.
pub(crate) fn normalize(draft: &Draft) -> Result<Connection, Error> {
    let mut settings = draft.settings.clone();
    validate_name(&settings.name)?;
    let engine = draft.engine.ok_or_else(|| invalid("engine must be postgres or mysql"))?;
    validate_host(&settings.host)?;
    let port = match draft.port {
        0 => engine.default_port(),
        port => u16::try_from(port).map_err(|_| invalid("port must be between 1 and 65535"))?,
    };
    validate_database(&settings.database)?;
    validate_user(&settings.user)?;
    settings.env_label = normalize_label(&settings.env_label)?;
    if !valid_color(&settings.color) {
        return Err(invalid("color must be empty or #rrggbb"));
    }
    validate_comment(&settings.comment)?;
    validate_list("schema filter", &settings.schema_filter, MAX_FILTER_ENTRIES)?;
    validate_list("sensitive columns", &settings.sensitive_columns, MAX_SENSITIVE_ENTRIES)?;
    // Trim each dot-separated part and drop entries that become empty so legacy blank entries
    // can be cleaned on save without breaking Go's empty-entry validation vector.
    for entry in &mut settings.sensitive_columns {
        if entry.trim().is_empty() {
            entry.clear();
        } else {
            *entry = entry.split('.').map(str::trim).collect::<Vec<_>>().join(".");
        }
    }
    settings.sensitive_columns.retain(|e| !e.is_empty());
    let scope = validate_scope(draft.scope_kind, &draft.workspace_id)?;
    let ssl_mode = match draft.ssl_mode {
        SslChoice::Default => default_ssl_mode(&settings.host),
        SslChoice::Mode(mode) => mode,
        SslChoice::Unknown => return Err(invalid("ssl mode must be disable, require, verify-ca or verify-full")),
    };
    if ssl_mode == SslMode::Disable {
        // A disabled SSL keeps no file paths.
        for path in [&mut settings.ssl_ca_path, &mut settings.ssl_cert_path, &mut settings.ssl_key_path] {
            path.clear();
        }
    } else {
        validate_path("ssl ca path", &settings.ssl_ca_path)?;
        validate_path("ssl certificate path", &settings.ssl_cert_path)?;
        validate_path("ssl key path", &settings.ssl_key_path)?;
        validate_client_pair(&settings.ssl_cert_path, &settings.ssl_key_path)?;
    }
    let auth = draft.auth.ok_or_else(|| invalid("auth must be user_password or none"))?;
    let save_mode = draft.save_mode.ok_or_else(|| invalid("save mode must be FOREVER, UNTIL_RESTART or NEVER"))?;
    Ok(Connection {
        id: draft.id.clone(),
        settings,
        engine,
        port,
        auth,
        save_mode,
        ssl_mode,
        scope,
        has_password: false,
        has_key_password: false,
        created_at: SystemTime::UNIX_EPOCH,
        updated_at: SystemTime::UNIX_EPOCH,
    })
}
