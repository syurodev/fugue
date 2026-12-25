//! One transaction for a batch of appends: a savepoint per request, one commit, and the answers
//! only after it.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{Connection, Transaction, TransactionBehavior};
use fugue_vault::{Snapshot, State};

use crate::append;
use crate::error::{refusal_of, sql, unavailable, Refusal};
use crate::statement::{self, CACHED_STATEMENTS};
use crate::store::Context;
use crate::types::Event;
use crate::writer::Pending;

/// What each request of a batch gets, in order.
type Outcomes = Vec<Result<i64, Error>>;

pub(crate) const SAVEPOINT: &str = "SAVEPOINT request";
pub(crate) const RELEASE: &str = "RELEASE request";
const ROLLBACK_TO: &str = "ROLLBACK TO request";

/// The vault locked between the start of the batch and its commit, which therefore did not happen.
struct Relocked;

pub(crate) fn commit(conn: &mut Connection, context: &Context, mut requests: Vec<Pending>) {
    // A caller that left before its request joined the batch cancelled it.
    requests.retain(|request| !request.reply.is_closed());
    if requests.is_empty() {
        return;
    }
    conn.set_prepared_statement_cache_capacity(CACHED_STATEMENTS);
    let epoch = context.vault.snapshot();
    let outcomes = match attempt(conn, context, &requests, Some(&epoch)) {
        Ok(outcomes) => outcomes,
        // Once more without the protected requests: they fail closed, the others still commit.
        // Without an epoch there is nothing to lock underneath.
        Err(Relocked) => attempt(conn, context, &requests, None).unwrap_or_default(),
    };
    for (request, outcome) in requests.into_iter().zip(outcomes) {
        // The caller may be gone; its request has joined and stands.
        let _ = request.reply.send(outcome);
    }
}

fn locked() -> Error {
    unavailable(Refusal::VaultLocked.error())
}

/// Why a request is refused before it touches the database.
fn refused(context: &Context, request: &Pending, epoch: Option<&Snapshot>) -> Option<Error> {
    if context.purges.is_purged(&request.session_id) {
        return Some(Refusal::Purged.error());
    }
    let unlocked = epoch.is_some_and(|epoch| epoch.state == State::Unlocked);
    (protected(request) && !unlocked).then(locked)
}

fn protected(request: &Pending) -> bool {
    request.events.iter().any(Event::is_protected)
}

/// Fails every request that was not refused on its own with the failure of the transaction.
fn fail_all(outcomes: &mut Outcomes, total: usize, cause: &Error) -> Outcomes {
    let failed = || unavailable(cause.to_string());
    outcomes.iter_mut().filter(|outcome| outcome.is_ok()).for_each(|outcome| *outcome = Err(failed()));
    outcomes.resize_with(total, || Err(failed()));
    std::mem::take(outcomes)
}

fn attempt(conn: &mut Connection, context: &Context, requests: &[Pending], epoch: Option<&Snapshot>) -> Result<Outcomes, Relocked> {
    let mut outcomes = Outcomes::with_capacity(requests.len());
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(tx) => tx,
        Err(err) => return Ok(fail_all(&mut outcomes, requests.len(), &sql("begin the append")(err))),
    };
    let mut guarded = false;
    for request in requests {
        if let Some(refusal) = refused(context, request, epoch) {
            outcomes.push(Err(refusal));
            continue;
        }
        let outcome = in_savepoint(&tx, context, request).map_err(|err| {
            // A lock while the request was sealing is told as what it is.
            let relocked = protected(request) && epoch != Some(&context.vault.snapshot());
            if relocked && refusal_of(&err).is_none() {
                locked()
            } else {
                err
            }
        });
        // Some SQLite failures roll the whole transaction back. Going on would commit the
        // following requests one by one and lose the earlier ones.
        if tx.is_autocommit() {
            let cause = outcome.err().unwrap_or_else(|| unavailable("the transaction was rolled back"));
            return Ok(fail_all(&mut outcomes, requests.len(), &cause));
        }
        guarded |= outcome.is_ok() && protected(request);
        outcomes.push(outcome);
    }
    if outcomes.iter().all(Result::is_err) {
        // Dropping the transaction rolls it back.
        return Ok(outcomes);
    }
    #[cfg(test)]
    if let Err(fault) = context.probe.before_commit() {
        return Ok(fail_all(&mut outcomes, requests.len(), &fault));
    }
    let committed = match epoch.filter(|_| guarded) {
        Some(epoch) => commit_unlocked(context, epoch, tx)?,
        None => tx.commit().map_err(sql("commit the append")),
    };
    Ok(match committed {
        Ok(()) => {
            #[cfg(test)]
            context.probe.committed();
            outcomes
        }
        Err(cause) => fail_all(&mut outcomes, requests.len(), &cause),
    })
}

/// Commits under the vault epoch. A lock waits for the commit; one that came first refuses it.
fn commit_unlocked(context: &Context, epoch: &Snapshot, tx: Transaction<'_>) -> Result<Result<(), Error>, Relocked> {
    let mut ran = false;
    let outcome = context.vault.with_unlocked(epoch, || {
        ran = true;
        tx.commit().map_err(sql("commit the append"))
    });
    if ran {
        Ok(outcome)
    } else {
        Err(Relocked)
    }
}

/// Runs one request so that its failure undoes it alone.
fn in_savepoint(conn: &Connection, context: &Context, request: &Pending) -> Result<i64, Error> {
    statement::execute(conn, SAVEPOINT, []).map_err(sql("open a savepoint"))?;
    let outcome = append::apply(conn, context, request);
    let end: &[&str] = if outcome.is_ok() { &[RELEASE] } else { &[ROLLBACK_TO, RELEASE] };
    if !conn.is_autocommit() {
        if let Err(err) = end.iter().try_for_each(|sql| statement::execute(conn, sql, []).map(drop)) {
            // What the request wrote cannot be told apart any more: give up the transaction.
            let _ = conn.execute_batch("ROLLBACK");
            return Err(sql("close a savepoint")(err));
        }
    }
    outcome
}
