//! What the calls of a session may have created (FUG-685): a request is kept here until the host
//! heard from GitHub when it was opened. None is a link, counted or shown.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{params, TransactionBehavior};
use fugue_vault::Snapshot;

use crate::commit::commit_under;
use crate::error::sql;
use crate::pulls::{prune, MAX_SESSION_PULLS};
use crate::store::VendorStore;

/// The asks about a candidate whose repository `gh` cannot resolve, after which it goes to the end
/// of the order, and is forgotten once its call is also old: the address was made up, or the
/// account has no access, which another account of the same user may have.
const MAX_UNRESOLVED: i64 = 5;

/// A request a call of a session may have created. It is no link until `gh` says when it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub repo: String,
    pub number: i64,
    /// When the call that printed its address was stored, and when its result was.
    pub started_at: String,
    pub ended_at: String,
}

impl VendorStore {
    /// Notes that a call of `session` may have created `pulls`, and answers how many of them are
    /// new: neither linked nor noted before. A session keeps [`MAX_SESSION_PULLS`] of them.
    pub async fn add_candidates(
        &self,
        under: &Snapshot,
        session: &str,
        pulls: Vec<(String, i64)>,
        started_at: String,
        ended_at: String,
    ) -> Result<usize, Error> {
        let (session, under) = (session.to_owned(), under.clone());
        self.run(move |conn, context| {
            let failed = sql("note the pull requests");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            let mut added = 0;
            for (repo, number) in pulls {
                added += tx
                    .execute(
                        "INSERT INTO vendor_session_pull_candidates(session_id,repo,number,started_at,ended_at)
                         SELECT ?1,?2,?3,?4,?5 WHERE NOT EXISTS
                         (SELECT 1 FROM vendor_session_pulls WHERE session_id=?1 AND repo=?2 AND number=?3 AND by_call=1)
                         ON CONFLICT DO NOTHING",
                        params![session, repo, number, started_at, ended_at],
                    )
                    .map_err(&failed)?;
            }
            tx.execute(
                "DELETE FROM vendor_session_pull_candidates WHERE rowid IN (SELECT rowid FROM vendor_session_pull_candidates
                 WHERE session_id=?1 ORDER BY rowid DESC LIMIT -1 OFFSET ?2)",
                params![session, MAX_SESSION_PULLS as i64],
            )
            .map_err(&failed)?;
            commit_under(context, &under, tx, "note the pull requests")?;
            Ok(added)
        })
        .await
    }

    /// What of `session` is not decided yet: those never asked about first, then the longest ago, and
    /// last those whose repository did not resolve [`MAX_UNRESOLVED`] times.
    pub async fn candidates(&self, session: &str) -> Result<Vec<Candidate>, Error> {
        let session = session.to_owned();
        self.run(move |conn, _| {
            let failed = sql("read the noted pull requests");
            let mut statement = conn
                .prepare(
                    "SELECT repo,number,started_at,ended_at FROM vendor_session_pull_candidates WHERE session_id=?1
                     ORDER BY unresolved>=?3, tried, rowid LIMIT ?2",
                )
                .map_err(&failed)?;
            let rows = statement
                .query_map(params![session, MAX_SESSION_PULLS as i64, MAX_UNRESOLVED], |row| {
                    Ok(Candidate { repo: row.get(0)?, number: row.get(1)?, started_at: row.get(2)?, ended_at: row.get(3)? })
                })
                .map_err(&failed)?;
            rows.collect::<Result<_, _>>().map_err(&failed)
        })
        .await
    }

    /// Notes that the candidate was asked about and stays. One whose repository was `unresolved`
    /// [`MAX_UNRESOLVED`] times is forgotten if its call is also `old`; true when it was.
    pub async fn tried(
        &self,
        under: &Snapshot,
        session: &str,
        repo: &str,
        number: i64,
        unresolved: bool,
        old: bool,
    ) -> Result<bool, Error> {
        let (session, repo, under) = (session.to_owned(), repo.to_owned(), under.clone());
        self.run(move |conn, context| {
            let failed = sql("note an ask about a pull request");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            tx.execute(
                "UPDATE vendor_session_pull_candidates SET unresolved=unresolved+?4,
                 tried=(SELECT MAX(tried)+1 FROM vendor_session_pull_candidates)
                 WHERE session_id=?1 AND repo=?2 AND number=?3",
                params![session, repo, number, i64::from(unresolved)],
            )
            .map_err(&failed)?;
            let forgotten = tx
                .execute(
                    "DELETE FROM vendor_session_pull_candidates WHERE session_id=?1 AND repo=?2 AND number=?3 AND unresolved>=?4 AND ?5",
                    params![session, repo, number, MAX_UNRESOLVED, unresolved && old],
                )
                .map_err(&failed)?;
            commit_under(context, &under, tx, "note an ask about a pull request")?;
            Ok(forgotten > 0)
        })
        .await
    }

    /// Up to `limit` sessions with something not decided: those with one never asked about first,
    /// the last noted before the others, then those asked about the longest ago, and last those
    /// with nothing but repositories that did not resolve [`MAX_UNRESOLVED`] times.
    pub async fn candidate_sessions(&self, limit: usize) -> Result<Vec<String>, Error> {
        self.run(move |conn, _| {
            let failed = sql("read the noted pull requests");
            let mut statement = conn
                .prepare(
                    "SELECT session_id FROM vendor_session_pull_candidates GROUP BY session_id
                     ORDER BY MIN(unresolved>=?2), MIN(CASE WHEN unresolved<?2 THEN tried END), MIN(tried), MAX(rowid) DESC
                     LIMIT ?1",
                )
                .map_err(&failed)?;
            let rows = statement.query_map(params![limit as i64, MAX_UNRESOLVED], |row| row.get(0)).map_err(&failed)?;
            rows.collect::<Result<_, _>>().map_err(&failed)
        })
        .await
    }

    /// Forgets the candidate; one `created` by the session becomes its link, and stops being the
    /// link of any other session that had it by the branch alone. `None` when it did
    /// not become one, else the sessions it was taken from. `created` is the repository as GitHub
    /// spells it, for one the session created.
    pub async fn decide(
        &self,
        under: &Snapshot,
        session: &str,
        repo: &str,
        number: i64,
        created: Option<String>,
    ) -> Result<Option<Vec<String>>, Error> {
        let (session, repo, under) = (session.to_owned(), repo.to_owned(), under.clone());
        self.run(move |conn, context| {
            let failed = sql("decide on a pull request");
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            let noted = tx
                .execute(
                    "DELETE FROM vendor_session_pull_candidates WHERE session_id=?1 AND repo=?2 AND number=?3",
                    params![session, repo, number],
                )
                .map_err(&failed)?;
            // Gone meanwhile: the session was purged, or another read decided it.
            let Some(repo) = created.filter(|_| noted > 0) else {
                commit_under(context, &under, tx, "decide on a pull request")?;
                return Ok(None);
            };
            tx.execute(
                "INSERT INTO vendor_session_pulls(session_id,repo,number,linked_at,by_call) VALUES (?1,?2,?3,?4,1)
                 ON CONFLICT DO UPDATE SET by_call=1, repo=excluded.repo",
                params![session, repo, number, context.now()],
            )
            .map_err(&failed)?;
            let others = {
                let mut statement = tx
                    .prepare("DELETE FROM vendor_session_pulls WHERE repo=?2 AND number=?3 AND by_call=0 AND session_id<>?1 RETURNING session_id")
                    .map_err(&failed)?;
                let rows = statement.query_map(params![session, repo, number], |row| row.get(0)).map_err(&failed)?;
                rows.collect::<Result<Vec<String>, _>>().map_err(&failed)?
            };
            prune(&tx, &session).map_err(&failed)?;
            commit_under(context, &under, tx, "decide on a pull request")?;
            Ok(Some(others))
        })
        .await
    }
}
