//! An SSH configuration and the rules its fields obey (ssh.mdx §3): `model.go` and `validate.go`.
//! Every rule runs on what a client typed and on what the importer read, before either is stored
//! or shown.

use std::net::Ipv6Addr;
use std::ops::RangeInclusive;
use std::time::Duration;

use fugue_memory::{is_format, is_print};
use fugue_platform::errcode::{Code, Error};
use serde::{Deserialize, Serialize};

pub(crate) const DEFAULT_PORT: u32 = 22;
pub(super) const MAX_NAME_CHARS: usize = 100;
pub(super) const MAX_HOST_BYTES: usize = 253;
pub(super) const MAX_USER_BYTES: usize = 128;
pub(super) const MAX_KEY_PATH_BYTES: usize = 4096;
pub(super) const PORTS: RangeInclusive<u32> = 1..=65535;
/// The largest passphrase or password.
pub(crate) const MAX_SECRET_BYTES: usize = 4096;
/// The most configurations of one scope.
pub(crate) const MAX_CONFIGS: i64 = 512;
pub(super) const MAX_SCOPE_ID_BYTES: usize = 128;

/// How a configuration authenticates (SSH-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Auth {
    #[serde(rename = "KEY_FILE")]
    KeyFile,
    #[serde(rename = "AGENT")]
    Agent,
    #[serde(rename = "PASSWORD")]
    Password,
}

/// Where a passphrase or password is kept (SSH-03).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SaveMode {
    #[serde(rename = "FOREVER")]
    Forever,
    #[serde(rename = "UNTIL_RESTART")]
    UntilRestart,
    #[serde(rename = "NEVER")]
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeKind {
    Global,
    Workspace,
}

impl ScopeKind {
    /// The `scope_kind` column.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Workspace => "workspace",
        }
    }
}

/// Global, or a workspace with its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scope {
    pub(crate) kind: ScopeKind,
    pub(crate) workspace_id: String,
}

/// One configuration. It carries no secret: `has_secret` is the only thing it says about one.
/// `key_path` is the path as typed, never file content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Config {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: u32,
    pub(crate) user: String,
    pub(crate) auth: Auth,
    pub(crate) key_path: String,
    pub(crate) save_mode: SaveMode,
    pub(crate) proxy_jump_id: String,
    pub(crate) trusted_host_keys: Vec<String>,
    pub(crate) scope: Scope,
    pub(crate) has_secret: bool,
    /// Since the Unix epoch.
    pub(crate) created_at: Duration,
    pub(crate) updated_at: Duration,
}

/// The fields of a Save as they arrived. `None` is an enum value the client left out or that
/// this host does not know.
#[derive(Default)]
pub(crate) struct Draft {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: u32,
    pub(crate) user: String,
    pub(crate) auth: Option<Auth>,
    pub(crate) key_path: String,
    pub(crate) save_mode: Option<SaveMode>,
    pub(crate) proxy_jump_id: String,
    pub(crate) scope_kind: Option<ScopeKind>,
    pub(crate) workspace_id: String,
}

pub(crate) fn invalid(message: &'static str) -> Error {
    Error::new(Code::SSHInvalidConfig, message)
}

/// 1 to 100 printable characters, no space at either end (SSH-16).
pub(crate) fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty() {
        return Err(invalid("name must be valid UTF-8 and not empty"));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(invalid("name must be at most 100 characters"));
    }
    if !name.chars().all(is_print) {
        return Err(invalid("name must contain printable characters only"));
    }
    if name != name.trim() {
        return Err(invalid("name must not start or end with a space"));
    }
    Ok(())
}

/// ASCII letters and digits, `.`, `-`, `_` and `:` (for IPv6).
pub(crate) fn is_host_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':')
}

/// The allowlist keeps spaces, control characters and a leading `-` out, so a value that ever
/// reaches a command line cannot become an option (SSH-16).
pub(crate) fn validate_host(host: &str) -> Result<(), Error> {
    if host.is_empty() || host.len() > MAX_HOST_BYTES {
        return Err(invalid("host must be 1..253 characters"));
    }
    if host.starts_with('-') {
        return Err(invalid("host must not start with '-'"));
    }
    if !host.bytes().all(is_host_byte) {
        return Err(invalid("host may contain letters, digits and . - _ : only"));
    }
    if host.contains(':') && host.parse::<Ipv6Addr>().is_err() {
        return Err(invalid("host with ':' must be an IPv6 address"));
    }
    Ok(())
}

pub(crate) fn validate_user(user: &str) -> Result<(), Error> {
    if user.is_empty() || user.len() > MAX_USER_BYTES {
        return Err(invalid("user must be valid UTF-8 of 1..128 bytes"));
    }
    if user.starts_with('-') {
        return Err(invalid("user must not start with '-'"));
    }
    if user.chars().any(|c| c.is_whitespace() || c.is_control() || !is_print(c)) {
        return Err(invalid("user must not contain spaces or control characters"));
    }
    Ok(())
}

pub(crate) fn validate_port(port: u32) -> Result<(), Error> {
    if !PORTS.contains(&port) {
        return Err(invalid("port must be between 1 and 65535"));
    }
    Ok(())
}

/// A control character or a format character such as a bidi override.
fn has_control_or_format(text: &str) -> bool {
    text.chars().any(|c| c.is_control() || is_format(c))
}

/// Absolute, or starting with `~/`. It is stored as typed; its content is never read here.
pub(crate) fn validate_key_path(path: &str) -> Result<(), Error> {
    if path.is_empty() || path.len() > MAX_KEY_PATH_BYTES {
        return Err(invalid("key path must be valid UTF-8 of at most 4096 bytes"));
    }
    if has_control_or_format(path) {
        return Err(invalid("key path must not contain control or format characters"));
    }
    if !path.starts_with("~/") && !path.starts_with('/') {
        return Err(invalid("key path must be absolute or start with ~/"));
    }
    Ok(())
}

fn scope(kind: Option<ScopeKind>, workspace_id: String) -> Result<Scope, Error> {
    let kind = kind.ok_or_else(|| invalid("scope must be global or workspace"))?;
    match kind {
        ScopeKind::Global if !workspace_id.is_empty() => return Err(invalid("a global configuration has no workspace id")),
        ScopeKind::Global => {}
        ScopeKind::Workspace => {
            if workspace_id.is_empty() || workspace_id.len() > MAX_SCOPE_ID_BYTES {
                return Err(invalid("a workspace configuration needs a workspace id of at most 128 bytes"));
            }
            if has_control_or_format(&workspace_id) {
                return Err(invalid("workspace id must not contain control or format characters"));
            }
        }
    }
    Ok(Scope { kind, workspace_id })
}

/// Checks every field a client controls and gives the stored form: the default port, and no key
/// path unless the authentication is a key file. The times and what the host owns are empty.
pub(crate) fn normalize(draft: Draft) -> Result<Config, Error> {
    validate_name(&draft.name)?;
    validate_host(&draft.host)?;
    validate_user(&draft.user)?;
    let port = if draft.port == 0 { DEFAULT_PORT } else { draft.port };
    validate_port(port)?;
    let scope = scope(draft.scope_kind, draft.workspace_id)?;
    let (auth, key_path) = match draft.auth {
        Some(Auth::KeyFile) => {
            validate_key_path(&draft.key_path)?;
            (Auth::KeyFile, draft.key_path)
        }
        Some(auth) => (auth, String::new()),
        None => return Err(invalid("auth must be KEY_FILE, AGENT or PASSWORD")),
    };
    let save_mode = draft.save_mode.ok_or_else(|| invalid("save mode must be FOREVER, UNTIL_RESTART or NEVER"))?;
    Ok(Config {
        id: draft.id,
        name: draft.name,
        host: draft.host,
        port,
        user: draft.user,
        auth,
        key_path,
        save_mode,
        proxy_jump_id: draft.proxy_jump_id,
        trusted_host_keys: Vec::new(),
        scope,
        has_secret: false,
        created_at: Duration::ZERO,
        updated_at: Duration::ZERO,
    })
}
