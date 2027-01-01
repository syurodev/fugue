//! The values of the Database tree and of a connection test (FUG-528).
//!
//! What to keep:
//! - A name the server sent is a `DbIdent`: `name` goes back to the host as it is, `display` is drawn.
//! - `DbTestResult` holds server text: no derived `Debug`.
//! - A code or a kind this app does not know is `Unknown`.

use super::pb::database as pb;
use super::redacted::redacted_debug;
use super::workspace_config::clip;

/// The host cuts the server's message at 2 KiB; writing out hidden characters may grow it.
pub(crate) const MAX_SERVER_MESSAGE_BYTES: usize = 4096;
pub(crate) const MAX_SERVER_VERSION_BYTES: usize = 512;
const MAX_NAME_SHOWN_BYTES: usize = 1024;

/// A name the server sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbIdent {
    /// Exact: the key to send back. It may hold quotes, newlines and bidi characters.
    pub name: String,
    /// For showing: hidden characters are written out.
    pub display: String,
}

impl DbIdent {
    /// For a name the host sends without a display form (a database).
    pub fn of(name: String) -> Self {
        Self { display: clip(name.clone(), MAX_NAME_SHOWN_BYTES), name }
    }
}

impl From<pb::DbIdent> for DbIdent {
    fn from(ident: pb::DbIdent) -> Self {
        Self { name: ident.name, display: ident.display }
    }
}

/// What a partial catalog read lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbWarningCode {
    PermissionDenied,
    NotVisible,
    Truncated,
    SkippedName,
    DdlUnsupported,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbWarning {
    pub code: DbWarningCode,
    /// Display forms, not keys. Empty when the warning is about the whole list.
    pub schema: String,
    pub object: String,
}

impl From<pb::DbCatalogWarning> for DbWarning {
    fn from(w: pb::DbCatalogWarning) -> Self {
        let code = match w.code.as_str() {
            "permission_denied" => DbWarningCode::PermissionDenied,
            "not_visible" => DbWarningCode::NotVisible,
            "truncated" => DbWarningCode::Truncated,
            "skipped_name" => DbWarningCode::SkippedName,
            "ddl_unsupported" => DbWarningCode::DdlUnsupported,
            _ => DbWarningCode::Unknown,
        };
        Self { code, schema: w.schema, object: w.object }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbSchema {
    pub name: DbIdent,
    pub comment: String,
    /// False when the role may not use the schema: it cannot be opened.
    pub accessible: bool,
}

impl From<pb::DbSchema> for DbSchema {
    fn from(s: pb::DbSchema) -> Self {
        Self { name: s.name.unwrap_or_default().into(), comment: s.comment, accessible: s.accessible }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DbObjectKind {
    Table,
    View,
    MaterializedView,
    Sequence,
    Function,
    Procedure,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbObject {
    pub name: DbIdent,
    pub kind: DbObjectKind,
}

impl From<pb::DbObject> for DbObject {
    fn from(o: pb::DbObject) -> Self {
        let kind = match pb::DbObjectKind::try_from(o.kind) {
            Ok(pb::DbObjectKind::Table) => DbObjectKind::Table,
            Ok(pb::DbObjectKind::View) => DbObjectKind::View,
            Ok(pb::DbObjectKind::MaterializedView) => DbObjectKind::MaterializedView,
            Ok(pb::DbObjectKind::Sequence) => DbObjectKind::Sequence,
            Ok(pb::DbObjectKind::Function) => DbObjectKind::Function,
            Ok(pb::DbObjectKind::Procedure) => DbObjectKind::Procedure,
            _ => DbObjectKind::Unknown,
        };
        Self { name: o.name.unwrap_or_default().into(), kind }
    }
}

/// What the read of one tree node found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbNodeContent {
    /// The databases under a connection: as the host listed them, or the one the connection names.
    Databases(Vec<DbIdent>),
    Schemas {
        /// The database the server opened (PostgreSQL). Its name is empty when the host did not say.
        database_name: DbIdent,
        schemas: Vec<DbSchema>,
        warnings: Vec<DbWarning>,
    },
    Objects {
        objects: Vec<DbObject>,
        warnings: Vec<DbWarning>,
    },
}

/// One stage of a connection test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbStep {
    Tunnel,
    Tcp,
    Ssl,
    Auth,
    Database,
    Query,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbStepStatus {
    Ok,
    Failed,
    Unknown,
}

/// The outcome of one step: stable codes, never a host, a user or a password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbTestStep {
    pub step: DbStep,
    pub status: DbStepStatus,
    pub error_code: String,
    /// The SSH service's code when the tunnel step failed.
    pub tunnel_error_code: String,
}

impl From<pb::DbTestStep> for DbTestStep {
    fn from(s: pb::DbTestStep) -> Self {
        let step = match pb::DbStep::try_from(s.step) {
            Ok(pb::DbStep::Tunnel) => DbStep::Tunnel,
            Ok(pb::DbStep::Tcp) => DbStep::Tcp,
            Ok(pb::DbStep::Ssl) => DbStep::Ssl,
            Ok(pb::DbStep::Auth) => DbStep::Auth,
            Ok(pb::DbStep::Database) => DbStep::Database,
            Ok(pb::DbStep::Query) => DbStep::Query,
            _ => DbStep::Unknown,
        };
        let status = match pb::DbStepStatus::try_from(s.status) {
            Ok(pb::DbStepStatus::Ok) => DbStepStatus::Ok,
            Ok(pb::DbStepStatus::Failed) => DbStepStatus::Failed,
            _ => DbStepStatus::Unknown,
        };
        Self { step, status, error_code: s.error_code, tunnel_error_code: s.tunnel_error_code }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DbTestResult {
    pub ok: bool,
    pub failed: Option<DbTestStep>,
    /// Text of the server, untrusted: draw it as plain text only.
    pub server_version: String,
    /// The server's error with the password replaced. Untrusted, may name the user: plain text, never logged.
    pub server_message: String,
}

redacted_debug!(DbTestResult, "DbTestResult", ok, failed);

impl From<pb::DbTestResult> for DbTestResult {
    fn from(r: pb::DbTestResult) -> Self {
        Self {
            ok: r.ok,
            failed: r.failed.map(DbTestStep::from),
            server_version: clip(r.server_version, MAX_SERVER_VERSION_BYTES),
            server_message: clip(r.server_message, MAX_SERVER_MESSAGE_BYTES),
        }
    }
}
