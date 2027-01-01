//! Layer 4b role privilege check on the agent's fresh PostgreSQL connection.
//!
//! Runs inside its own short `BEGIN READ ONLY` transaction with `SET LOCAL search_path = pg_catalog`
//! (DBA-15) so nothing resolves outside `pg_catalog` and the agent's own `search_path` is left
//! untouched. Any label other than exact `"dev"` refuses powerful or unreadable roles.

use fugue_platform::errcode::Error;

use super::policy::refuse;
use crate::pg::params::PgTx;
use crate::pg::PgSessionState;
use crate::transport::DbStream;

/// Checks whether `current_user` or `session_user` is a superuser, a member of any superuser role,
/// or a member of server-file, program, or signal roles.
pub(crate) const PG_AGENT_ROLE_SQL: &str = "\
SELECT COALESCE((SELECT r.rolsuper FROM pg_catalog.pg_roles r WHERE r.rolname = current_user), false) \
OR COALESCE((SELECT r.rolsuper FROM pg_catalog.pg_roles r WHERE r.rolname = session_user), false) \
OR EXISTS (SELECT 1 FROM pg_catalog.pg_roles r WHERE r.rolsuper \
  AND (pg_catalog.pg_has_role(current_user, r.oid, 'MEMBER') \
       OR pg_catalog.pg_has_role(session_user, r.oid, 'MEMBER'))) \
OR pg_catalog.pg_has_role(current_user, 'pg_read_server_files', 'MEMBER') \
OR pg_catalog.pg_has_role(current_user, 'pg_write_server_files', 'MEMBER') \
OR pg_catalog.pg_has_role(current_user, 'pg_execute_server_program', 'MEMBER') \
OR pg_catalog.pg_has_role(current_user, 'pg_signal_backend', 'MEMBER') \
OR pg_catalog.pg_has_role(session_user, 'pg_read_server_files', 'MEMBER') \
OR pg_catalog.pg_has_role(session_user, 'pg_write_server_files', 'MEMBER') \
OR pg_catalog.pg_has_role(session_user, 'pg_execute_server_program', 'MEMBER') \
OR pg_catalog.pg_has_role(session_user, 'pg_signal_backend', 'MEMBER')";

const REFUSE_ROLE: &str = "the connection's database role is too powerful for an agent on a label other than dev \
(a superuser, or able to read or write server files, run programs or signal sessions); use a read-only role";
const NOTE_ROLE_POWERFUL: &str = "this connection's database role is more powerful than an agent needs \
(superuser or file, program or signal rights); it is allowed on dev only; use a read-only role";
const NOTE_ROLE_UNKNOWN: &str = "this connection's role could not be checked; it is allowed on dev only";

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoleState {
    Modest,
    Powerful,
    Unknown,
}

async fn read_role(stream: &mut DbStream, state: &mut PgSessionState) -> RoleState {
    let mut tx = match PgTx::begin_read_only(stream, state).await {
        Ok(tx) => tx,
        Err(_) => return RoleState::Unknown,
    };
    let res = tx.query_params(PG_AGENT_ROLE_SQL, &[], 1).await;
    let role_state = match &res {
        Ok(rows) => match rows.first().and_then(|r| r.first()).and_then(Option::as_deref) {
            Some(b"f") => RoleState::Modest,
            Some(b"t") => RoleState::Powerful,
            _ => RoleState::Unknown,
        },
        Err(_) => RoleState::Unknown,
    };
    let _ = match &res {
        Ok(_) if tx.is_healthy() => tx.commit().await,
        _ if tx.is_healthy() => tx.rollback().await,
        _ => Ok(false),
    };
    role_state
}

/// Evaluates the connection role and returns an optional `role_note` for `dev`.
/// Unknown environment labels are never treated as `dev`.
pub(crate) async fn check_pg_role(stream: &mut DbStream, state: &mut PgSessionState, env_label: &str) -> Result<Option<String>, Error> {
    match read_role(stream, state).await {
        RoleState::Modest => Ok(None),
        RoleState::Powerful if env_label == "dev" => Ok(Some(NOTE_ROLE_POWERFUL.to_owned())),
        RoleState::Unknown if env_label == "dev" => Ok(Some(NOTE_ROLE_UNKNOWN.to_owned())),
        RoleState::Powerful | RoleState::Unknown => Err(refuse(REFUSE_ROLE)),
    }
}
