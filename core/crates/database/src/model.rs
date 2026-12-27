//! A connection as it is stored and as a client drafts it.

use std::time::SystemTime;

use fugue_environments::{TAG_DEV, TAG_STG, TAG_UAT};
use fugue_platform::redact::Secret;
use serde::{Deserialize, Serialize};

/// The most characters of a connection name.
pub const MAX_NAME_CHARS: usize = 100;
/// The longest host name (the DNS limit).
pub const MAX_HOST_BYTES: usize = 253;
/// The longest user or database name.
pub const MAX_IDENT_BYTES: usize = 128;
/// The longest certificate or key path.
pub const MAX_PATH_BYTES: usize = 4096;
/// The longest environment label.
pub const MAX_LABEL_BYTES: usize = 32;
/// The most characters of a comment.
pub const MAX_COMMENT_CHARS: usize = 1000;
/// The most schema filter entries.
pub const MAX_FILTER_ENTRIES: usize = 64;
/// The most sensitive column patterns.
pub const MAX_SENSITIVE_ENTRIES: usize = 256;
/// The longest schema filter entry or column pattern.
pub const MAX_PATTERN_BYTES: usize = 512;
/// The largest password or key password.
pub const MAX_SECRET_BYTES: usize = 4096;
/// The most connections of one scope.
pub const MAX_CONNECTIONS: i64 = 512;
/// The longest workspace id.
pub const MAX_SCOPE_ID_BYTES: usize = 128;
/// The longest connection URL that is read.
pub const MAX_URL_BYTES: usize = 8 * 1024;

/// The database engine of a connection. MariaDB uses `MySql`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    #[serde(rename = "postgres")]
    Postgres,
    #[serde(rename = "mysql")]
    MySql,
}

impl Engine {
    /// The standard port.
    pub fn default_port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::MySql => 3306,
        }
    }
}

/// How a connection authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Auth {
    #[serde(rename = "user_password")]
    UserPassword,
    #[serde(rename = "none")]
    None,
}

/// Where a password is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveMode {
    /// The secret store.
    #[serde(rename = "FOREVER")]
    Forever,
    /// The host's memory, until it stops or the vault locks.
    #[serde(rename = "UNTIL_RESTART")]
    UntilRestart,
    /// Nowhere: it is asked for before each attempt.
    #[serde(rename = "NEVER")]
    Never,
}

/// The SSL mode. The order is the strength: a later one checks more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SslMode {
    #[serde(rename = "disable")]
    Disable,
    #[serde(rename = "require")]
    Require,
    #[serde(rename = "verify-ca")]
    VerifyCa,
    #[serde(rename = "verify-full")]
    VerifyFull,
}

/// What a request says about the SSL mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SslChoice {
    /// Nothing: `require`, or `disable` for a loopback host.
    #[default]
    Default,
    Mode(SslMode),
    /// A value the host does not know; refused.
    Unknown,
}

/// Where a connection is visible. The text is the `scope_kind` column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Global,
    Workspace,
}

impl ScopeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Workspace => "workspace",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "global" => Some(Self::Global),
            "workspace" => Some(Self::Workspace),
            _ => None,
        }
    }
}

/// Global, or a workspace with its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub kind: ScopeKind,
    pub workspace_id: String,
}

/// The settings of one connection, without its identity. Paths are as typed; the files are read
/// at each connect and never kept.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Settings {
    pub name: String,
    pub host: String,
    pub database: String,
    pub user: String,
    /// Empty when the connection goes direct.
    pub ssh_config_id: String,
    pub ssl_ca_path: String,
    pub ssl_cert_path: String,
    pub ssl_key_path: String,
    pub env_label: String,
    pub color: String,
    pub comment: String,
    pub schema_filter: Vec<String>,
    pub sensitive_columns: Vec<String>,
    pub warn_before_prod_writes: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let text = String::new;
        Self {
            name: text(),
            host: text(),
            database: text(),
            user: text(),
            ssh_config_id: text(),
            ssl_ca_path: text(),
            ssl_cert_path: text(),
            ssl_key_path: text(),
            env_label: text(),
            color: text(),
            comment: text(),
            schema_filter: Vec::new(),
            sensitive_columns: Vec::new(),
            warn_before_prod_writes: true,
        }
    }
}

/// A connection as a client sends it, unchecked.
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug))]
pub struct Draft {
    /// Empty creates a connection.
    pub id: String,
    pub settings: Settings,
    pub engine: Option<Engine>,
    /// 0 means the engine's port.
    pub port: u32,
    pub auth: Option<Auth>,
    pub save_mode: Option<SaveMode>,
    pub ssl_mode: SslChoice,
    pub scope_kind: Option<ScopeKind>,
    pub workspace_id: String,
}

/// One stored connection. It holds no secret: `has_password` and `has_key_password` are all it
/// says about one.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Connection {
    pub id: String,
    pub settings: Settings,
    pub engine: Engine,
    pub port: u16,
    pub auth: Auth,
    pub save_mode: SaveMode,
    pub ssl_mode: SslMode,
    pub scope: Scope,
    pub has_password: bool,
    pub has_key_password: bool,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl Connection {
    /// Whether the connection gets the prod treatment: every label but `dev`, `uat` and `stg`.
    pub fn prod_like(&self) -> bool {
        prod_like(&self.settings.env_label)
    }
}

/// [`Connection::prod_like`] of a label that is not in a stored connection yet.
pub fn prod_like(env_label: &str) -> bool {
    !matches!(env_label, TAG_DEV | TAG_UAT | TAG_STG)
}

/// What a locked vault still shows of a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub id: String,
    pub name: String,
    pub scope: Scope,
}

/// One connection of a list the vault is open for.
#[cfg_attr(test, derive(Debug))]
pub enum Listed {
    Open(Box<Connection>),
    /// Its record does not open: only its name, id and scope are known.
    Damaged(Summary),
}

/// The answer of a list. While the vault is locked it names the connections and nothing more.
#[cfg_attr(test, derive(Debug))]
pub enum Listing {
    Full(Vec<Listed>),
    Withheld(Vec<Summary>),
}

/// The secrets that travel with a save or a test.
#[derive(Debug, Default)]
pub struct Secrets {
    pub password: Secret<Vec<u8>>,
    pub key_password: Secret<Vec<u8>>,
}

/// A save request. `pending_id` names a password a parsed URL left in memory; it is used only
/// when `secrets.password` is empty.
#[derive(Default)]
pub struct SaveInput {
    pub draft: Draft,
    pub secrets: Secrets,
    pub clear_password: bool,
    pub clear_key_password: bool,
    pub pending_id: String,
}
