//! The pull requests of a session (FUG-685): the repository, the number and what `gh` last said of
//! them. No title and no other text of GitHub is written; the address follows from the two.
//!
//! Which pull requests belong to a session is decided by the host. The store keeps at most
//! [`MAX_SESSION_PULLS`] a session and the marker of the one pass over its stored transcript.

use std::collections::HashMap;

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{self, params, Connection, TransactionBehavior};
use fugue_vault::Snapshot;

use crate::commit::commit_under;
use crate::error::{invalid, sql};
use crate::store::VendorStore;

/// The most pull requests one session keeps: the last linked ones.
pub const MAX_SESSION_PULLS: usize = 32;

/// One pull request of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPull {
    /// `<owner>/<name>` on github.com.
    pub repo: String,
    pub number: i64,
    /// `open`, `draft`, `merged`, `closed`, or empty while `gh` has not said.
    pub state: String,
    pub additions: i64,
    pub deletions: i64,
}

/// What a row of the sidebar shows of a session's pull requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullSummary {
    pub count: u32,
    /// The state that stands for all of them: open before draft, then merged, closed and unknown.
    pub state: String,
}

/// The oldest links of `session` make room. The row tells the order: the times as text do not sort.
pub(crate) fn prune(conn: &Connection, session: &str) -> Result<(), rusqlite::Error> {
    conn.execute(
        "DELETE FROM vendor_session_pulls WHERE rowid IN (SELECT rowid FROM vendor_session_pulls
         WHERE session_id=?1 ORDER BY rowid DESC LIMIT -1 OFFSET ?2)",
        params![session, MAX_SESSION_PULLS as i64],
    )
    .map(drop)
}

impl VendorStore {
    /// Records that `session` created `pulls`, and answers how many of them are new to it.
    pub async fn link_pulls(&self, under: &Snapshot, session: &str, pulls: Vec<(String, i64)>) -> Result<usize, Error> {
        let (session, under) = (session.to_owned(), under.clone());
        self.run(move |conn, context| {
            let failed = sql("link the pull requests");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            let now = context.now();
            let mut added = 0;
            let skip = pulls.len().saturating_sub(MAX_SESSION_PULLS);
            for (repo, number) in pulls.into_iter().skip(skip) {
                added += tx
                    .execute(
                        "INSERT INTO vendor_session_pulls(session_id,repo,number,linked_at) VALUES (?1,?2,?3,?4)
                         ON CONFLICT DO NOTHING",
                        params![session, repo, number, now],
                    )
                    .map_err(&failed)?;
            }
            prune(&tx, &session).map_err(&failed)?;
            commit_under(context, &under, tx, "link the pull requests")?;
            Ok(added)
        })
        .await
    }

    /// Which of `pulls` a session other than `session` has linked by its own call, wherever it ran.
    pub async fn created_elsewhere(&self, session: &str, pulls: Vec<(String, i64)>) -> Result<Vec<(String, i64)>, Error> {
        let session = session.to_owned();
        self.run(move |conn, _| {
            let failed = sql("read who created the pull requests");
            let mut statement = conn
                .prepare("SELECT EXISTS(SELECT 1 FROM vendor_session_pulls WHERE repo=?1 AND number=?2 AND by_call=1 AND session_id<>?3)")
                .map_err(&failed)?;
            let mut found = Vec::new();
            for (repo, number) in pulls {
                if statement.query_row(params![repo, number, session], |row| row.get::<_, bool>(0)).map_err(&failed)? {
                    found.push((repo, number));
                }
            }
            Ok(found)
        })
        .await
    }

    /// The pull requests of `session`, the last linked first.
    pub async fn session_pulls(&self, session: &str) -> Result<Vec<SessionPull>, Error> {
        let session = session.to_owned();
        self.run(move |conn, _| {
            let failed = sql("read the pull requests");
            let mut statement = conn
                .prepare(
                    "SELECT repo,number,state,additions,deletions FROM vendor_session_pulls WHERE session_id=?
                     ORDER BY rowid DESC LIMIT ?",
                )
                .map_err(&failed)?;
            let rows = statement
                .query_map(params![session, MAX_SESSION_PULLS as i64], |row| {
                    let (repo, number, state) = (row.get(0)?, row.get(1)?, row.get(2)?);
                    Ok(SessionPull { repo, number, state, additions: row.get(3)?, deletions: row.get(4)? })
                })
                .map_err(&failed)?;
            rows.collect::<Result<_, _>>().map_err(&failed)
        })
        .await
    }

    /// The count and the leading state of every session that has pull requests, by session id.
    pub async fn pull_summaries(&self) -> Result<HashMap<String, PullSummary>, Error> {
        self.run(move |conn, _| {
            let failed = sql("read the pull requests");
            let mut statement = conn
                .prepare(
                    "SELECT session_id, COUNT(*),
                     MIN(CASE state WHEN 'open' THEN 1 WHEN 'draft' THEN 2 WHEN 'merged' THEN 3 WHEN 'closed' THEN 4 ELSE 5 END)
                     FROM vendor_session_pulls GROUP BY session_id",
                )
                .map_err(&failed)?;
            let rows = statement
                .query_map([], |row| {
                    let session: String = row.get(0)?;
                    let count = u32::try_from(row.get::<_, i64>(1)?).unwrap_or_default();
                    let state = ["open", "draft", "merged", "closed"].get((row.get::<_, i64>(2)? - 1) as usize);
                    Ok((session, PullSummary { count, state: state.copied().unwrap_or_default().to_owned() }))
                })
                .map_err(&failed)?;
            rows.collect::<Result<_, _>>().map_err(&failed)
        })
        .await
    }

    /// Records what `gh` said of one pull request, for every session that has it. Answers whether
    /// any of them changed.
    pub async fn record_pull(&self, under: &Snapshot, pull: SessionPull) -> Result<bool, Error> {
        if !matches!(pull.state.as_str(), "" | "open" | "draft" | "merged" | "closed") {
            return Err(invalid("invalid pull request state"));
        }
        let under = under.clone();
        self.run(move |conn, context| {
            let failed = sql("record the pull request");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            let changed = tx
                .execute(
                    "UPDATE vendor_session_pulls SET state=?3, additions=?4, deletions=?5
                     WHERE repo=?1 AND number=?2 AND (state<>?3 OR additions<>?4 OR deletions<>?5)",
                    params![pull.repo, pull.number, pull.state, pull.additions.max(0), pull.deletions.max(0)],
                )
                .map_err(&failed)?;
            commit_under(context, &under, tx, "record the pull request")?;
            Ok(changed > 0)
        })
        .await
    }

    /// What tells the sessions there are now from those made later.
    pub async fn session_horizon(&self) -> Result<i64, Error> {
        self.run(move |conn, _| {
            conn.query_row("SELECT IFNULL(MAX(rowid),0) FROM vendor_sessions", [], |row| row.get(0)).map_err(sql("find the newest session"))
        })
        .await
    }

    /// Marks every session made after `horizon` as looked through, but for those of `except`.
    pub async fn mark_scanned_above(&self, horizon: i64, except: Vec<String>) -> Result<(), Error> {
        self.run(move |conn, context| {
            let mut statement = conn
                .prepare_cached(
                    "INSERT INTO vendor_session_pull_scans(session_id,scanned_at)
                     SELECT session_id,?2 FROM vendor_sessions WHERE rowid>?1
                     AND session_id NOT IN (SELECT value FROM json_each(?3))
                     ON CONFLICT DO NOTHING",
                )
                .map_err(sql("mark the sessions looked through"))?;
            let except = serde_json::to_string(&except).unwrap_or_else(|_| "[]".to_owned());
            statement.execute(params![horizon, context.now(), except]).map(drop).map_err(sql("mark the sessions looked through"))
        })
        .await
    }

    /// Takes back that `sessions` were looked through, so that the next pass reads them again.
    pub async fn unmark_scanned(&self, sessions: Vec<String>) -> Result<(), Error> {
        self.run(move |conn, _| {
            let sessions = serde_json::to_string(&sessions).unwrap_or_else(|_| "[]".to_owned());
            conn.execute("DELETE FROM vendor_session_pull_scans WHERE session_id IN (SELECT value FROM json_each(?1))", [sessions])
                .map(drop)
                .map_err(sql("unmark the sessions looked through"))
        })
        .await
    }

    /// The sessions of one worktree and branch: their ids with the times they were made.
    pub async fn sessions_on(&self, worktree_path: &str, branch: &str) -> Result<Vec<(String, String)>, Error> {
        let (worktree_path, branch) = (worktree_path.to_owned(), branch.to_owned());
        self.run(move |conn, _| {
            let failed = sql("read the sessions of a branch");
            let mut statement =
                conn.prepare("SELECT session_id,created_at FROM vendor_sessions WHERE worktree_path=?1 AND branch=?2").map_err(&failed)?;
            let rows = statement.query_map([worktree_path, branch], |row| Ok((row.get(0)?, row.get(1)?))).map_err(&failed)?;
            rows.collect::<Result<_, _>>().map_err(&failed)
        })
        .await
    }

    /// Up to `limit` sessions whose stored transcript was not looked through, the newest first.
    pub async fn unscanned_sessions(&self, limit: usize) -> Result<Vec<String>, Error> {
        self.run(move |conn, _| {
            let failed = sql("read the sessions to look through");
            let mut statement = conn
                .prepare(
                    "SELECT session_id FROM vendor_sessions s WHERE NOT EXISTS
                     (SELECT 1 FROM vendor_session_pull_scans p WHERE p.session_id=s.session_id)
                     ORDER BY created_at DESC, session_id LIMIT ?",
                )
                .map_err(&failed)?;
            let rows = statement.query_map([limit as i64], |row| row.get(0)).map_err(&failed)?;
            rows.collect::<Result<_, _>>().map_err(&failed)
        })
        .await
    }

    pub async fn mark_scanned(&self, session: &str) -> Result<(), Error> {
        let session = session.to_owned();
        self.run(move |conn, context| {
            conn.execute(
                "INSERT INTO vendor_session_pull_scans(session_id,scanned_at) VALUES (?1,?2) ON CONFLICT DO NOTHING",
                params![session, context.now()],
            )
            .map(drop)
            .map_err(sql("mark the session looked through"))
        })
        .await
    }

    /// The finished calls of one of `tools` in `session` below sequence `before`, the newest first:
    /// their item ids with their sequences. Reads no content.
    pub async fn succeeded_calls(
        &self,
        session: &str,
        tools: [&'static str; 2],
        before: i64,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, Error> {
        let session = session.to_owned();
        self.run(move |conn, _| {
            let failed = sql("read the tool calls");
            let mut statement = conn
                .prepare(
                    "SELECT item_id,sequence FROM vendor_transcript_items WHERE kind='tool_call' AND session_id=?1
                     AND sequence<?2 AND json_extract(metadata,'$.tool') IN (?3,?4)
                     AND json_extract(metadata,'$.status')='succeeded' ORDER BY sequence DESC LIMIT ?5",
                )
                .map_err(&failed)?;
            let values = params![session, before, tools[0], tools[1], limit as i64];
            let rows = statement.query_map(values, |row| Ok((row.get(0)?, row.get(1)?))).map_err(&failed)?;
            rows.collect::<Result<_, _>>().map_err(&failed)
        })
        .await
    }
}
