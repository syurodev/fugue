//! The cross-session change journal behind the vendor-sessions topic. Every session creation and
//! projected state change writes one row in the transaction of the session row, so a list plus the
//! changes after its cursor has no gap.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{params, Connection};

use crate::error::{invalid, sql, unavailable, Refusal};
use crate::session::{self, sessions_in_order};
use crate::statement;
use crate::store::{Context, VendorStore};
use crate::types::Session;

/// The newest rows the journal keeps. Its sequence never goes back, so a cursor older than the
/// oldest row is a gap and is refused.
pub const CHANGE_JOURNAL_RETENTION: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Created,
    StateChanged,
}

impl ChangeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::StateChanged => "state_changed",
        }
    }
}

/// One journal row: identity and state only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionChange {
    pub sequence: i64,
    pub session_id: String,
    pub kind: ChangeKind,
    pub state: String,
    pub waiting_reason: String,
    /// The session's mode and effort when the change committed.
    pub permission_mode: String,
    pub effort: String,
}

pub(crate) const RECORD: &str =
    "INSERT INTO vendor_session_changes(session_id,kind,state,waiting_reason,recorded_at,permission_mode,effort)
     VALUES (?1,?2,?3,?4,?5,COALESCE((SELECT permission_mode FROM vendor_sessions WHERE session_id=?1),''),
         COALESCE((SELECT effort FROM vendor_sessions WHERE session_id=?1),''))";
pub(crate) const PRUNE: &str = "DELETE FROM vendor_session_changes WHERE seq IN (
     SELECT seq FROM vendor_session_changes ORDER BY seq DESC LIMIT -1 OFFSET ?)";

pub(crate) fn record(
    conn: &Connection,
    context: &Context,
    session: &str,
    kind: ChangeKind,
    state: &str,
    waiting_reason: &str,
    now: &str,
) -> Result<(), Error> {
    statement::execute(conn, RECORD, params![session, kind.as_str(), state, waiting_reason, now])
        .map_err(sql("record the session change"))?;
    prune(conn, context.change_retention)
}

/// Every insert prunes in its own transaction, so the journal never exceeds its bound.
pub(crate) fn prune(conn: &Connection, retention: usize) -> Result<(), Error> {
    statement::execute(conn, PRUNE, [i64::try_from(retention).unwrap_or(i64::MAX)]).map_err(sql("prune the session changes"))?;
    Ok(())
}

fn changes_since(conn: &Connection, after: i64, limit: usize) -> Result<Vec<SessionChange>, Error> {
    let failed = sql("read the session changes");
    let oldest: Option<i64> = conn.query_row("SELECT MIN(seq) FROM vendor_session_changes", [], |row| row.get(0)).map_err(&failed)?;
    if oldest.is_some_and(|oldest| after.saturating_add(1) < oldest) {
        return Err(Refusal::ChangeCursorTooOld.error());
    }
    let mut statement = conn
        .prepare(
            "SELECT seq,session_id,kind,state,waiting_reason,permission_mode,effort
             FROM vendor_session_changes WHERE seq>? ORDER BY seq LIMIT ?",
        )
        .map_err(&failed)?;
    let rows = statement
        .query_map(params![after, limit as i64], |row| {
            let kind: String = row.get(2)?;
            let change = SessionChange {
                sequence: row.get(0)?,
                session_id: row.get(1)?,
                kind: ChangeKind::Created,
                state: row.get(3)?,
                waiting_reason: row.get(4)?,
                permission_mode: row.get(5)?,
                effort: row.get(6)?,
            };
            Ok((kind, change))
        })
        .map_err(&failed)?;
    rows.map(|row| {
        let (kind, mut change) = row.map_err(&failed)?;
        change.kind = match kind.as_str() {
            "created" => ChangeKind::Created,
            "state_changed" => ChangeKind::StateChanged,
            _ => return Err(unavailable("unknown change kind")),
        };
        Ok(change)
    })
    .collect()
}

impl VendorStore {
    /// The newest change of a session, zero when the journal holds none.
    pub async fn command_revision(&self, session_id: &str) -> Result<i64, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| {
            conn.query_row(
                "SELECT COALESCE(MAX(c.seq),0) FROM vendor_sessions s
                 LEFT JOIN vendor_session_changes c ON c.session_id=s.session_id WHERE s.session_id=?",
                [session],
                |row| row.get(0),
            )
            .map_err(sql("read the session revision"))
        })
        .await
    }

    /// At most `limit` changes after `after`, oldest first.
    pub async fn session_changes_since(&self, after: i64, limit: usize) -> Result<Vec<SessionChange>, Error> {
        if !(1..=CHANGE_JOURNAL_RETENTION).contains(&limit) {
            return Err(invalid("invalid page limit"));
        }
        self.run(move |conn, _| changes_since(conn, after, limit)).await
    }

    /// Every session and the journal's last sequence, read together.
    pub async fn session_list(&self) -> Result<(Vec<Session>, i64), Error> {
        self.run(|conn, _| {
            let last = conn
                .query_row("SELECT COALESCE(MAX(seq),0) FROM vendor_session_changes", [], |row| row.get(0))
                .map_err(sql("read the session changes"))?;
            Ok((session::query(conn, &sessions_in_order(), [])?, last))
        })
        .await
    }
}
