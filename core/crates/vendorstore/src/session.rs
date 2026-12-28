//! Session rows: creation, policy, recovery and the reads of the row itself.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{params, Connection, Params, Row, TransactionBehavior};

use crate::append::{self, nullable};
use crate::changes::{self, ChangeKind};
use crate::error::{sql, Refusal};
use crate::store::{Context, VendorStore};
use crate::types::{ProcessIdentity, Session};
use crate::validate;

const COLUMNS: &str = "SELECT session_id,vendor,account_id,role,state,last_sequence,COALESCE(team_id,''),
    COALESCE(task_id,''),resume_handle,process_pid,process_start_token,process_scope_unit,
    approval_mode,policy_revision,waiting_reason,close_reason,stop_proof,created_at,updated_at,
    workspace_id,workspace_root,model,effort,permission_mode,title_payload_id,branch,worktree_path
    FROM vendor_sessions";

pub(crate) fn sessions_in_order() -> String {
    format!("{COLUMNS} ORDER BY created_at,session_id")
}

fn scan(row: &Row<'_>) -> Result<Session, fugue_storage::rusqlite::Error> {
    Ok(Session {
        id: row.get(0)?,
        vendor: row.get(1)?,
        account_id: row.get(2)?,
        role: row.get(3)?,
        state: row.get(4)?,
        last_sequence: row.get(5)?,
        team_id: row.get(6)?,
        task_id: row.get(7)?,
        resume_handle: row.get(8)?,
        process_pid: row.get(9)?,
        process_start_token: row.get(10)?,
        process_scope_unit: row.get(11)?,
        approval_mode: row.get(12)?,
        policy_revision: row.get(13)?,
        waiting_reason: row.get(14)?,
        close_reason: row.get(15)?,
        stop_proof: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
        workspace_id: row.get(19)?,
        workspace_root: row.get(20)?,
        model: row.get(21)?,
        effort: row.get(22)?,
        permission_mode: row.get(23)?,
        title_payload_id: row.get(24)?,
        branch: row.get(25)?,
        worktree_path: row.get(26)?,
    })
}

pub(crate) fn query(conn: &Connection, statement: &str, values: impl Params) -> Result<Vec<Session>, Error> {
    let failed = sql("read the sessions");
    let mut statement = conn.prepare(statement).map_err(&failed)?;
    let rows = statement.query_map(values, scan).map_err(&failed)?;
    rows.collect::<Result<_, _>>().map_err(&failed)
}

pub(crate) fn read(conn: &Connection, session: &str) -> Result<Session, Error> {
    let found = query(conn, &format!("{COLUMNS} WHERE session_id=?"), [session])?;
    found.into_iter().next().ok_or_else(|| Refusal::SessionNotFound.error())
}

fn create(conn: &mut Connection, context: &Context, session: &Session) -> Result<(), Error> {
    let failed = sql("create the session");
    if context.purges.is_purged(&session.id) {
        return Err(Refusal::Purged.error());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
    append::reject_purged(&tx, &session.id)?;
    let now = context.now();
    tx.execute(
        "INSERT INTO vendor_sessions(
             session_id,vendor,account_id,role,state,created_at,updated_at,team_id,task_id,
             resume_handle,process_pid,process_start_token,process_scope_unit,last_sequence,
             approval_mode,waiting_reason,stop_proof,close_reason,workspace_id,workspace_root,
             model,effort,permission_mode,branch,worktree_path)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,1,?,?,?,?,?,?,?,?,?,?,?)",
        params![
            session.id,
            session.vendor,
            session.account_id,
            session.role,
            session.state,
            now,
            now,
            nullable(&session.team_id),
            nullable(&session.task_id),
            session.resume_handle,
            session.process_pid,
            session.process_start_token,
            session.process_scope_unit,
            session.approval_mode,
            session.waiting_reason,
            session.stop_proof,
            session.close_reason,
            session.workspace_id,
            session.workspace_root,
            session.model,
            session.effort,
            session.permission_mode,
            session.branch,
            session.worktree_path
        ],
    )
    .map_err(&failed)?;
    tx.execute(
        "INSERT INTO vendor_events(session_id,sequence,event_type,recorded_at) VALUES (?,1,'VendorSessionStarted',?)",
        [&session.id, &now],
    )
    .map_err(&failed)?;
    changes::record(&tx, context, &session.id, ChangeKind::Created, &session.state, &session.waiting_reason, &now)?;
    tx.commit().map_err(&failed)
}

fn update_policy(conn: &Connection, context: &Context, session: &str, expected: i64, mode: &str) -> Result<(), Error> {
    if context.purges.is_purged(session) {
        return Err(Refusal::Purged.error());
    }
    validate::approval_mode(mode)?;
    // A statement of its own is its own transaction: durable when it returns.
    let updated = conn
        .execute(
            "UPDATE vendor_sessions SET approval_mode=?,policy_revision=policy_revision+1,updated_at=?
             WHERE session_id=? AND policy_revision=? AND policy_revision<9223372036854775807 AND state <> 'closed'",
            params![mode, context.now(), session, expected],
        )
        .map_err(sql("update the policy"))?;
    if updated != 1 {
        return Err(append::missed_update(conn, session)?);
    }
    Ok(())
}

fn recovery_identities(conn: &Connection) -> Result<Vec<ProcessIdentity>, Error> {
    let failed = sql("read the recovery identities");
    let mut statement = conn
        .prepare(
            "SELECT session_id,process_pid,process_start_token,process_scope_unit,state='closed',stop_proof='unknown'
             FROM vendor_sessions ORDER BY session_id",
        )
        .map_err(&failed)?;
    let rows = statement
        .query_map([], |row| {
            let closed: bool = row.get(4)?;
            let unknown: bool = row.get(5)?;
            let identity = ProcessIdentity {
                session_id: row.get(0)?,
                pid: row.get(1)?,
                start_token: row.get(2)?,
                scope_unit: row.get(3)?,
                closed_unproved: closed && unknown,
            };
            Ok((closed, identity))
        })
        .map_err(&failed)?;
    let mut identities = Vec::new();
    for row in rows {
        let (closed, identity) = row.map_err(&failed)?;
        if identity.closed_unproved || (identity.pid > 0 && !closed) {
            identities.push(identity);
        }
    }
    Ok(identities)
}

/// Marks open turns unknown and unfinished sessions detached, without replaying anything. A start of
/// the host is no activity: `updated_at` stays.
fn recover(conn: &mut Connection, context: &Context) -> Result<Vec<ProcessIdentity>, Error> {
    let failed = sql("recover");
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
    let identities = recovery_identities(&tx)?;
    let now = context.now();
    tx.execute("UPDATE vendor_turns SET outcome='unknown',ended_at=? WHERE outcome=''", [&now]).map_err(&failed)?;
    tx.execute(
        "INSERT INTO vendor_session_changes(session_id,kind,state,waiting_reason,recorded_at)
         SELECT session_id,'state_changed','detached','',? FROM vendor_sessions
         WHERE state NOT IN ('closed','detached') ORDER BY session_id",
        [&now],
    )
    .map_err(&failed)?;
    // The bulk insert bypasses `changes::record`, so it prunes here.
    changes::prune(&tx, context.change_retention)?;
    tx.execute("UPDATE vendor_sessions SET state='detached',waiting_reason='' WHERE state <> 'closed'", []).map_err(&failed)?;
    tx.commit().map_err(&failed)?;
    Ok(identities)
}

/// The approval mode of a session, read on the database thread: for a write another owner commits
/// in the same transaction, so that no change of the policy falls between.
pub fn approval_mode(conn: &Connection, session: &str) -> Result<String, Error> {
    read(conn, session).map(|session| session.approval_mode)
}

impl VendorStore {
    /// Creates the session and its first event together.
    pub async fn create_session(&self, mut session: Session) -> Result<(), Error> {
        validate::session(&mut session)?;
        self.run(move |conn, context| create(conn, context, &session)).await
    }

    /// Changes the approval mode at the expected policy revision.
    pub async fn update_policy(&self, session_id: &str, expected: i64, mode: &str) -> Result<(), Error> {
        let (session, mode) = (session_id.to_owned(), mode.to_owned());
        self.run(move |conn, context| update_policy(conn, context, &session, expected, &mode)).await
    }

    /// Detaches what a previous host left unfinished and returns the processes to reconcile: those
    /// of every session not closed, and of closed ones never proved stopped. It is uncapped, as
    /// in Go, and belongs to the start of the host.
    pub async fn recover(&self) -> Result<Vec<ProcessIdentity>, Error> {
        self.run(recover).await
    }

    /// Records that the process tree of a closed session is now known to be gone. A proof is no
    /// activity: `updated_at`, which dates the close in the session list, stays.
    pub async fn prove_closed_stop(&self, session_id: &str) -> Result<(), Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| {
            conn.execute(
                "UPDATE vendor_sessions SET stop_proof='proved'
                 WHERE session_id=? AND state='closed' AND stop_proof='unknown'",
                [session],
            )
            .map_err(sql("prove the stop"))?;
            Ok(())
        })
        .await
    }

    /// The session row with its last sequence.
    pub async fn snapshot(&self, session_id: &str) -> Result<Session, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| read(conn, &session)).await
    }

    /// Every session, oldest first.
    pub async fn list_sessions(&self) -> Result<Vec<Session>, Error> {
        self.run(|conn, _| query(conn, &sessions_in_order(), [])).await
    }
}
