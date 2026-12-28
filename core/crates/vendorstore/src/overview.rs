//! The session overview behind the durable topic snapshot, and the turns of a session.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{Connection, OptionalExtension};

use crate::error::sql;
use crate::read::{item_columns, items, turn_join};
use crate::session;
use crate::store::VendorStore;
use crate::types::{Session, StoredItem, TurnState};

/// The items whose latest metadata still describes an open state; every other kind is complete
/// once recorded.
const OPEN_ITEMS: &str = concat!(
    "SELECT ",
    item_columns!(),
    " FROM vendor_transcript_items i",
    turn_join!(),
    "WHERE i.session_id=? AND i.kind IN ('tool_call','subagent','task_link','approval','team_proposal') AND (
        i.kind IN ('tool_call','subagent') AND json_extract(i.metadata,'$.status') IN ('pending','running')
        OR i.kind='task_link' AND json_extract(i.metadata,'$.status') IN
            ('queued','starting','running','asking','checking','review','integrating')
        OR i.kind='approval' AND json_extract(i.metadata,'$.decision')=''
        OR i.kind='team_proposal' AND json_extract(i.metadata,'$.decision')='pending'
    ) ORDER BY i.sequence"
);

fn turns(conn: &Connection, session: &str, only_open: bool) -> Result<Vec<TurnState>, Error> {
    let failed = sql("read the turns");
    let mut statement = conn
        .prepare("SELECT turn_id,origin,outcome FROM vendor_turns WHERE session_id=? AND (outcome='' OR ?) ORDER BY created_at,turn_id")
        .map_err(&failed)?;
    let rows = statement
        .query_map((session, !only_open), |row| {
            let outcome: String = row.get(2)?;
            let state = if outcome.is_empty() { "running" } else { "ended" };
            Ok(TurnState { id: row.get(0)?, origin: row.get(1)?, state: state.to_owned(), outcome })
        })
        .map_err(&failed)?;
    rows.collect::<Result<_, _>>().map_err(&failed)
}

pub(crate) fn last_outcome(conn: &Connection, session: &str) -> Result<String, Error> {
    let outcome = conn
        .query_row("SELECT outcome FROM vendor_turns WHERE session_id=? ORDER BY created_at DESC,turn_id DESC LIMIT 1", [session], |row| {
            row.get(0)
        })
        .optional()
        .map_err(sql("read the last outcome"))?;
    Ok(outcome.unwrap_or_default())
}

impl VendorStore {
    /// The session row, its open turns and its open items, all of one store sequence.
    pub async fn overview(&self, session_id: &str) -> Result<(Session, Vec<TurnState>, Vec<StoredItem>), Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| {
            // One call on the one connection: nothing writes between these reads.
            let row = session::read(conn, &session)?;
            Ok((row, turns(conn, &session, true)?, items(conn, OPEN_ITEMS, [&session])?))
        })
        .await
    }

    /// Every turn, open and ended, oldest first.
    pub async fn session_turns(&self, session_id: &str) -> Result<Vec<TurnState>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| turns(conn, &session, false)).await
    }

    /// The outcome of the newest turn; empty while it is open or when there is none.
    pub async fn last_turn_outcome(&self, session_id: &str) -> Result<String, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| last_outcome(conn, &session)).await
    }
}
