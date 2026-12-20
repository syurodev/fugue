//! The sessions the link follows (FUG-435): the whole set arrives with `Command::Follow`, and the worker opens the
//! two topics of each session that was added (`transcript:<id>` for durable items and turn states,
//! `transcript-delta:<id>` for the text being written) and closes the pair of each one that was removed. Rows are
//! read by the store through `Command::Rows`; the topics only say that something moved.
//!
//! A set is normalised first (empty ids dropped, repeats folded into the first), and one over `MAX_FOLLOWED` is
//! refused whole: the followed set stays as it was and the store is told with `Update::FollowRefused`, so no
//! session is ever dropped from a request without anyone knowing.

use super::router::Router;
use super::subscriptions::{Flow, Handler, Source, Subscriptions};
use super::topics::{self, transcript_change};
use super::worker::Updates;
use super::{rows_link, Live, Update};

/// The most sessions followed at once: one per slot of the grid.
pub const MAX_FOLLOWED: usize = 6;

/// A requested set that was not taken because it holds more sessions than `MAX_FOLLOWED`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowRefused {
    /// How many distinct sessions the set held.
    pub requested: usize,
    pub max: usize,
}

/// What changes when the followed set becomes the requested one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The requested set, normalised: it becomes the followed set.
    pub(crate) set: Vec<String>,
    pub(crate) add: Vec<String>,
    pub(crate) remove: Vec<String>,
}

/// The requested ids without empty ones and without repeats, in the order given.
fn normalised(requested: Vec<String>) -> Vec<String> {
    let mut set: Vec<String> = Vec::with_capacity(requested.len());
    for id in requested {
        if !id.is_empty() && !set.contains(&id) {
            set.push(id);
        }
    }
    set
}

/// The difference between what is followed and what is asked for. A new order alone changes nothing.
pub(crate) fn plan(followed: &[String], requested: Vec<String>) -> Result<Plan, FollowRefused> {
    let set = normalised(requested);
    if set.len() > MAX_FOLLOWED {
        return Err(FollowRefused { requested: set.len(), max: MAX_FOLLOWED });
    }
    let add = set.iter().filter(|id| !followed.contains(id)).cloned().collect();
    let remove = followed.iter().filter(|id| !set.contains(id)).cloned().collect();
    Ok(Plan { set, add, remove })
}

/// Takes the requested set while the link has no connection: it is kept and opened on connect. A session removed
/// or added in the meantime loses its cursors, so on connect it starts from a snapshot as one followed over a
/// connection does. A refused set is reported and the kept one stays.
pub(crate) fn keep(router: &Router, wanted: &mut Vec<String>, updates: &Updates, requested: Vec<String>) {
    match plan(wanted, requested) {
        Ok(plan) => {
            for id in plan.remove.iter().chain(&plan.add) {
                router.forget(&topics::transcript_topic(id));
                router.forget(&topics::transcript_delta_topic(id));
            }
            *wanted = plan.set;
        }
        Err(refused) => updates.send(Update::FollowRefused(refused)),
    }
}

/// Moves the followed set to the requested one over a connection: each added session starts from a snapshot, each
/// removed one stops and forgets its cursors.
pub(crate) fn apply<S: Source>(subs: &mut Subscriptions<S>, updates: &Updates, wanted: &mut Vec<String>, requested: Vec<String>) {
    match plan(wanted, requested) {
        Ok(plan) => {
            for id in &plan.remove {
                close_session(subs, id);
            }
            for id in &plan.add {
                open_session(subs, updates, id, true);
            }
            *wanted = plan.set;
        }
        Err(refused) => updates.send(Update::FollowRefused(refused)),
    }
}

/// After a connect: every followed session is opened again from its cursor. The store reads the tail again when a
/// topic says `Resync`.
pub(crate) fn resume<S: Source>(subs: &mut Subscriptions<S>, updates: &Updates, wanted: &[String]) {
    for id in wanted {
        open_session(subs, updates, id, false);
    }
}

pub(crate) fn close_session<S: Source>(subs: &mut Subscriptions<S>, id: &str) {
    subs.remove(&topics::transcript_topic(id));
    subs.remove(&topics::transcript_delta_topic(id));
}

/// Follows a session's two topics. `fresh` is a session the user just showed, whose view starts empty, so the
/// topics must start from a snapshot; a reconnect keeps the view and resumes from the cursor.
pub(crate) fn open_session<S: Source>(subs: &mut Subscriptions<S>, updates: &Updates, id: &str, fresh: bool) {
    let topic = topics::transcript_topic(id);
    let delta_topic = topics::transcript_delta_topic(id);
    if fresh {
        subs.forget(&topic);
        subs.forget(&delta_topic);
    }
    let (session_id, sink, resync) = (id.to_owned(), updates.clone(), updates.clone());
    let resync_id = id.to_owned();
    subs.add(
        &topic,
        Handler::new(
            move |message| match transcript_change(message) {
                Some(live) => sink.live(session_id.clone(), live),
                None => Flow::Continue,
            },
            move || resync.send(Update::Live { session_id: resync_id.clone(), live: Live::Resync }),
        ),
    );
    let (session_id, sink) = (id.to_owned(), updates.clone());
    subs.add(
        &delta_topic,
        Handler::new(
            move |message| match rows_link::delta_change(message) {
                Some(live) => sink.live(session_id.clone(), live),
                None => Flow::Continue,
            },
            || {},
        ),
    );
}

#[cfg(test)]
mod tests;
