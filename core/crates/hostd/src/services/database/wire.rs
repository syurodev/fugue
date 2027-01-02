//! The messages of the service and the module's types, mapped as `protoDBConnection` and
//! `dbConnectionFromProto` of the Go host map them.

use std::time::{SystemTime, UNIX_EPOCH};

use fugue_database::{
    prod_like, Auth, Connection, Draft, Engine, HistoryEntry, Listed, SaveMode, Scope, ScopeKind, Settings, SslChoice, SslMode, StepEvent,
    Summary, TestResult, TestStep, TestStepStatus,
};
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_rpc::RpcResult;

use crate::errors::rpc_error;

/// The seconds of Go's zero time, which its answer to a read URL holds as both times.
const GO_ZERO_SECONDS: i64 = -62_135_596_800;

/// Sets a timestamp field from seconds since 1970, rounded down, and the nanoseconds after them.
macro_rules! stamp {
    ($field:expr, $at:expr) => {
        let (seconds, nanos) = $at;
        let field = $field.get_or_insert_default();
        (field.seconds, field.nanos) = (seconds, nanos);
    };
}

pub(super) fn since_epoch(at: SystemTime) -> (i64, i32) {
    let whole = |seconds: u64| i64::try_from(seconds).unwrap_or(i64::MAX);
    let nanos = |nanos: u32| i32::try_from(nanos).unwrap_or(0);
    match at.duration_since(UNIX_EPOCH) {
        Ok(after) => (whole(after.as_secs()), nanos(after.subsec_nanos())),
        Err(before) => {
            let before = before.duration();
            match before.subsec_nanos() {
                0 => (-whole(before.as_secs()), 0),
                rest => (-whole(before.as_secs()) - 1, nanos(1_000_000_000 - rest)),
            }
        }
    }
}

/// Converts a protobuf timestamp `(seconds, nanos)` into a [`SystemTime`].
pub(super) fn timestamp(seconds: i64, nanos: i32) -> RpcResult<SystemTime> {
    let bad = || rpc_error(&Error::new(Code::InvalidArgument, "expected_updated_at is not a valid timestamp"));
    if !(0..1_000_000_000).contains(&nanos) {
        return Err(bad());
    }
    let nanos = u32::try_from(nanos).map_err(|_| bad())?;
    let time = if seconds >= 0 {
        UNIX_EPOCH.checked_add(std::time::Duration::new(seconds.unsigned_abs(), nanos))
    } else if nanos == 0 {
        UNIX_EPOCH.checked_sub(std::time::Duration::new(seconds.unsigned_abs(), 0))
    } else {
        let sub_secs = seconds.unsigned_abs().checked_sub(1).ok_or_else(bad)?;
        UNIX_EPOCH.checked_sub(std::time::Duration::new(sub_secs, 1_000_000_000 - nanos))
    };
    time.ok_or_else(bad)
}

fn scope_word(kind: ScopeKind) -> pb::DbScopeKind {
    match kind {
        ScopeKind::Global => pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL,
        ScopeKind::Workspace => pb::DbScopeKind::DB_SCOPE_KIND_WORKSPACE,
    }
}

fn engine_word(engine: Engine) -> pb::DbEngine {
    match engine {
        Engine::Postgres => pb::DbEngine::DB_ENGINE_POSTGRES,
        Engine::MySql => pb::DbEngine::DB_ENGINE_MYSQL,
    }
}

fn ssl_word(mode: SslMode) -> pb::DbSslMode {
    match mode {
        SslMode::Disable => pb::DbSslMode::DB_SSL_MODE_DISABLE,
        SslMode::Require => pb::DbSslMode::DB_SSL_MODE_REQUIRE,
        SslMode::VerifyCa => pb::DbSslMode::DB_SSL_MODE_VERIFY_CA,
        SslMode::VerifyFull => pb::DbSslMode::DB_SSL_MODE_VERIFY_FULL,
    }
}

/// The fields that come from the settings alone.
fn settings_of(settings: &Settings, mode: Option<SslMode>) -> pb::DbConnection {
    let mut out = pb::DbConnection {
        name: settings.name.clone(),
        host: settings.host.clone(),
        database: settings.database.clone(),
        user: settings.user.clone(),
        ssh_config_id: settings.ssh_config_id.clone(),
        env_label: settings.env_label.clone(),
        color: settings.color.clone(),
        comment: settings.comment.clone(),
        schema_filter: settings.schema_filter.clone(),
        sensitive_columns: settings.sensitive_columns.clone(),
        warn_before_prod_writes: Some(settings.warn_before_prod_writes),
        ..Default::default()
    };
    let ssl = out.ssl.get_or_insert_default();
    if let Some(mode) = mode {
        ssl.mode = ssl_word(mode).into();
    }
    ssl.ca_path = settings.ssl_ca_path.clone();
    ssl.cert_path = settings.ssl_cert_path.clone();
    ssl.key_path = settings.ssl_key_path.clone();
    out
}

pub(super) fn connection(c: &Connection) -> pb::DbConnection {
    let mut out = settings_of(&c.settings, Some(c.ssl_mode));
    out.id = c.id.clone();
    out.engine = engine_word(c.engine).into();
    out.port = u32::from(c.port);
    out.auth = match c.auth {
        Auth::UserPassword => pb::DbAuth::DB_AUTH_USER_PASSWORD,
        Auth::None => pb::DbAuth::DB_AUTH_NONE,
    }
    .into();
    out.save_mode = match c.save_mode {
        SaveMode::Forever => pb::DbSaveMode::DB_SAVE_MODE_FOREVER,
        SaveMode::UntilRestart => pb::DbSaveMode::DB_SAVE_MODE_UNTIL_RESTART,
        SaveMode::Never => pb::DbSaveMode::DB_SAVE_MODE_NEVER,
    }
    .into();
    out.scope_kind = scope_word(c.scope.kind).into();
    out.workspace_id = c.scope.workspace_id.clone();
    (out.has_password, out.has_key_password, out.prod_like) = (c.has_password, c.has_key_password, c.prod_like());
    stamp!(out.created_at, since_epoch(c.created_at));
    stamp!(out.updated_at, since_epoch(c.updated_at));
    out
}

pub(super) fn listed(entry: &Listed) -> pb::DbConnection {
    match entry {
        Listed::Open(c) => connection(c),
        // Nothing of a damaged record says that it is not production.
        Listed::Damaged(s) => pb::DbConnection { prod_like: true, ..summary(s) },
    }
}

/// What a locked vault shows of a connection, and the list of a damaged one.
pub(super) fn summary(s: &Summary) -> pb::DbConnection {
    let Scope { kind, workspace_id } = s.scope.clone();
    pb::DbConnection { id: s.id.clone(), name: s.name.clone(), scope_kind: scope_word(kind).into(), workspace_id, ..Default::default() }
}

/// What a read URL said, in the shape the Go host answers: the fields it did not say are unset
/// or Go's zero values.
pub(super) fn parsed(draft: &Draft) -> pb::DbConnection {
    let mode = match draft.ssl_mode {
        SslChoice::Mode(mode) => Some(mode),
        SslChoice::Default | SslChoice::Unknown => None,
    };
    let mut out = settings_of(&draft.settings, mode);
    if let Some(engine) = draft.engine {
        out.engine = engine_word(engine).into();
    }
    out.port = draft.port;
    out.prod_like = prod_like(&draft.settings.env_label);
    stamp!(out.created_at, (GO_ZERO_SECONDS, 0));
    stamp!(out.updated_at, (GO_ZERO_SECONDS, 0));
    out
}

/// A connection a client sent. A value the host does not know is left out, and the module then
/// refuses it; for the SSL mode, where leaving out means the default, it stays unknown.
pub(super) fn draft(given: pb::DbConnection) -> RpcResult<Draft> {
    if given.port > u32::from(u16::MAX) {
        return Err(rpc_error(&Error::new(Code::DatabaseInvalidConnection, "port must be between 1 and 65535")));
    }
    let engine = match given.engine.as_known() {
        Some(pb::DbEngine::DB_ENGINE_POSTGRES) => Some(Engine::Postgres),
        Some(pb::DbEngine::DB_ENGINE_MYSQL) => Some(Engine::MySql),
        Some(pb::DbEngine::DB_ENGINE_UNSPECIFIED) | None => None,
    };
    let auth = match given.auth.as_known() {
        Some(pb::DbAuth::DB_AUTH_USER_PASSWORD) => Some(Auth::UserPassword),
        Some(pb::DbAuth::DB_AUTH_NONE) => Some(Auth::None),
        Some(pb::DbAuth::DB_AUTH_UNSPECIFIED) | None => None,
    };
    let save_mode = match given.save_mode.as_known() {
        Some(pb::DbSaveMode::DB_SAVE_MODE_FOREVER) => Some(SaveMode::Forever),
        Some(pb::DbSaveMode::DB_SAVE_MODE_UNTIL_RESTART) => Some(SaveMode::UntilRestart),
        Some(pb::DbSaveMode::DB_SAVE_MODE_NEVER) => Some(SaveMode::Never),
        Some(pb::DbSaveMode::DB_SAVE_MODE_UNSPECIFIED) | None => None,
    };
    let scope_kind = match given.scope_kind.as_known() {
        Some(pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL) => Some(ScopeKind::Global),
        Some(pb::DbScopeKind::DB_SCOPE_KIND_WORKSPACE) => Some(ScopeKind::Workspace),
        Some(pb::DbScopeKind::DB_SCOPE_KIND_UNSPECIFIED) | None => None,
    };
    let ssl = given.ssl.into_option().unwrap_or_default();
    let ssl_mode = match ssl.mode.as_known() {
        Some(pb::DbSslMode::DB_SSL_MODE_UNSPECIFIED) => SslChoice::Default,
        Some(pb::DbSslMode::DB_SSL_MODE_DISABLE) => SslChoice::Mode(SslMode::Disable),
        Some(pb::DbSslMode::DB_SSL_MODE_REQUIRE) => SslChoice::Mode(SslMode::Require),
        Some(pb::DbSslMode::DB_SSL_MODE_VERIFY_CA) => SslChoice::Mode(SslMode::VerifyCa),
        Some(pb::DbSslMode::DB_SSL_MODE_VERIFY_FULL) => SslChoice::Mode(SslMode::VerifyFull),
        None => SslChoice::Unknown,
    };
    let settings = Settings {
        name: given.name,
        host: given.host,
        database: given.database,
        user: given.user,
        ssh_config_id: given.ssh_config_id,
        ssl_ca_path: ssl.ca_path,
        ssl_cert_path: ssl.cert_path,
        ssl_key_path: ssl.key_path,
        env_label: given.env_label,
        color: given.color,
        comment: given.comment,
        schema_filter: given.schema_filter,
        sensitive_columns: given.sensitive_columns,
        warn_before_prod_writes: given.warn_before_prod_writes.unwrap_or(true),
    };
    Ok(Draft { id: given.id, settings, engine, port: given.port, auth, save_mode, ssl_mode, scope_kind, workspace_id: given.workspace_id })
}

pub(super) fn test_step(ev: &StepEvent) -> pb::DbTestStep {
    let step = match ev.step {
        TestStep::Tunnel => pb::DbStep::DB_STEP_TUNNEL,
        TestStep::Tcp => pb::DbStep::DB_STEP_TCP,
        TestStep::Ssl => pb::DbStep::DB_STEP_SSL,
        TestStep::Auth => pb::DbStep::DB_STEP_AUTH,
        TestStep::Database => pb::DbStep::DB_STEP_DATABASE,
        TestStep::Query => pb::DbStep::DB_STEP_QUERY,
    };
    let status = match ev.status {
        TestStepStatus::Ok => pb::DbStepStatus::DB_STEP_STATUS_OK,
        TestStepStatus::Failed => pb::DbStepStatus::DB_STEP_STATUS_FAILED,
    };
    pb::DbTestStep {
        step: step.into(),
        status: status.into(),
        error_code: ev.error_code.map(|c| c.to_string()).unwrap_or_default(),
        tunnel_error_code: ev.tunnel_error_code.map(|c| c.to_string()).unwrap_or_default(),
        ..Default::default()
    }
}

pub(super) fn test_step_response(ev: &StepEvent) -> pb::TestConnectionResponse {
    pb::TestConnectionResponse { event: Some(pb::test_connection_response::Event::Step(Box::new(test_step(ev)))), ..Default::default() }
}

pub(super) fn test_result_response(res: TestResult) -> pb::TestConnectionResponse {
    let mut out =
        pb::DbTestResult { ok: res.ok, server_version: res.server_version, server_message: res.server_message, ..Default::default() };
    if let Some(failed) = res.failed {
        *out.failed.get_or_insert_default() = test_step(&failed);
    }
    pb::TestConnectionResponse { event: Some(pb::test_connection_response::Event::Result(Box::new(out))), ..Default::default() }
}

pub(super) fn entry(e: HistoryEntry) -> pb::DbHistoryEntry {
    let source = match e.source.as_str() {
        "user" => pb::DbHistorySource::DB_HISTORY_SOURCE_USER,
        "agent" => pb::DbHistorySource::DB_HISTORY_SOURCE_AGENT,
        _ => pb::DbHistorySource::DB_HISTORY_SOURCE_UNSPECIFIED,
    };
    let at = since_epoch(e.started_at);
    let mut out = pb::DbHistoryEntry {
        id: e.id,
        connection_id: e.connection_id,
        sql: e.sql,
        sql_truncated: e.sql_truncated,
        redacted: e.redacted,
        duration_ms: e.duration_ms,
        rows: e.rows,
        error_code: e.error_code,
        source: source.into(),
        ..Default::default()
    };
    stamp!(out.started_at, at);
    out
}

#[cfg(test)]
mod damaged {
    use fugue_database::{Listed, Scope, ScopeKind, Summary};

    #[test]
    fn a_damaged_record_counts_as_production() {
        let scope = Scope { kind: ScopeKind::Global, workspace_id: String::new() };
        let entry = Listed::Damaged(Summary { id: "id".to_owned(), name: "shop".to_owned(), scope });
        let out = super::listed(&entry);
        assert!(out.prod_like && out.name == "shop" && out.host.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one setting no served test can store: the host has no SSH configurations to check it.
    #[test]
    fn the_ssh_configuration_of_a_connection_is_mapped_both_ways() {
        let given = pb::DbConnection { ssh_config_id: "jump".to_owned(), ..Default::default() };
        let taken = draft(given).unwrap();
        assert_eq!(taken.settings.ssh_config_id, "jump");
        assert_eq!(settings_of(&taken.settings, None).ssh_config_id, "jump");
    }

    #[test]
    fn timestamps_round_trip_and_reject_invalid_nanos() {
        for at in [
            UNIX_EPOCH,
            UNIX_EPOCH + std::time::Duration::new(1_793_613_600, 123_000_000),
            UNIX_EPOCH - std::time::Duration::new(5, 0),
            UNIX_EPOCH - std::time::Duration::new(0, 250_000_000),
        ] {
            let (seconds, nanos) = since_epoch(at);
            assert_eq!(timestamp(seconds, nanos).unwrap(), at);
        }
        assert!(timestamp(0, -1).is_err());
        assert!(timestamp(0, 1_000_000_000).is_err());
    }
}
