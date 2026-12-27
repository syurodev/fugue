//! The transcript facts that already wait when one is read go to the journal with it, in one commit
//! (FUG-668). Nothing is waited for: a fact alone is stored at once. An observation that carries
//! anything but items, live text and activity ends the group and is handled alone, after it, and so
//! does live text of an item the group does not hold.

use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::{Events, Observation, Partial};
use fugue_vendorstore::{refusal_of, Refusal};
use futures::FutureExt;

use super::actor::{Actor, Fault};
use super::journal::{cut_off, strip};
use crate::services::transcript::{Prepared, Unstored};

/// The most observations read ahead: live text alone must not keep a commit waiting.
const MAX_OBSERVATIONS: usize = 64;
/// A group takes no further observation once it holds this many changes or this much content, so
/// that what waits behind it, and a vault lock, wait for one short commit.
const MAX_CHANGES: usize = 32;
const MAX_BYTES: usize = 1 << 20;

#[derive(Default)]
struct Group {
    changes: Vec<Prepared>,
    bytes: usize,
}

impl Group {
    fn push(&mut self, change: Prepared) {
        self.bytes += change.bytes();
        self.changes.push(change);
    }

    fn full(&self) -> bool {
        self.changes.len() >= MAX_CHANGES || self.bytes >= MAX_BYTES
    }

    fn holds(&self, item: &str) -> bool {
        self.changes.iter().any(|change| change.item.id == item)
    }

    /// Whether the live text is of a later item than what still waits here: the group goes first,
    /// so that the text never shows before what was said earlier.
    fn goes_before(&self, partial: Option<&Partial>) -> bool {
        !self.changes.is_empty() && partial.is_some_and(|partial| !self.holds(&partial.item_id))
    }
}

/// Whether the store or the transcript would have treated one of the changes on its own: the group
/// is then written again one by one, each as a write of its own.
fn one_by_one(err: &Error) -> bool {
    let special = [Refusal::PayloadLimit, Refusal::VaultLocked];
    // The two codes are those of an update the item does not allow, a missing item among them.
    refusal_of(err).is_some_and(|refusal| special.contains(&refusal)) || matches!(err.code(), Code::NotFound | Code::InvalidArgument)
}

impl Actor {
    /// Handles what the vendor's stream gave, and with it what already waits behind it. True once
    /// the stream ended.
    pub(super) async fn take(&mut self, observation: Option<Observation>, events: &mut Box<dyn Events>) -> bool {
        let Some(first) = observation else {
            Box::pin(self.output_ended()).await;
            return true;
        };
        let (mut group, mut next, mut alone) = (Group::default(), Some(first), None);
        let (mut read, mut ended) = (0, false);
        // Handled or dropped before the next one is read: it holds the live text.
        while let Some(observation) = next.take() {
            alone = self.join(&mut group, observation);
            read += 1;
            if alone.is_some() || read >= MAX_OBSERVATIONS || group.full() {
                break;
            }
            // Before anything else is read, as between two steps of the actor.
            self.follow_vault(events);
            match events.next().now_or_never() {
                Some(Some(observation)) => next = Some(observation),
                Some(None) => ended = true,
                None => {}
            }
        }
        // Boxed: these futures are large, and live text alone needs none of them.
        let mut handled = Ok(());
        if !group.changes.is_empty() {
            handled = Box::pin(self.store_group(group)).await;
        }
        if let Some(observation) = alone.filter(|_| handled.is_ok()) {
            handled = Box::pin(self.observe(observation)).await;
        }
        if let Err(fault) = handled {
            Box::pin(self.fail(fault)).await;
        }
        if ended && !self.finished {
            Box::pin(self.output_ended()).await;
        }
        ended
    }

    /// After a requested stop the result of that stop is what gets recorded.
    async fn output_ended(&mut self) {
        if self.live.close_requested().is_none() {
            let handled = self.exited().await;
            self.or_fail(handled).await;
        }
    }

    /// Whether all the observation asks for is to store items, show live text and set the activity.
    fn groupable(&self, observation: &Observation) -> bool {
        // Every field is named, so that a new one is decided here.
        let Observation {
            init,
            commands,
            records,
            updates: _,
            partial: _,
            turn_end,
            quota,
            server_request,
            // Of the adapter's own waits.
            control_response: _,
            steer,
            cancelled_request_id,
            ended_agents,
            permission_mode,
            title,
            activity: _,
            auth_failed,
            nested: _,
            subagent: _,
        } = observation;
        let acts = init.is_some()
            || commands.is_some()
            || turn_end.is_some()
            || quota.is_some()
            || *auth_failed
            || server_request.is_some()
            || steer.is_some()
            || !cancelled_request_id.is_empty()
            || !ended_agents.is_empty()
            || !permission_mode.is_empty()
            || !title.is_empty()
            // A title that waits for the vault is written by the next observation.
            || !self.pending_title.is_empty();
        // A vendor turn that is not open yet is opened by an event and a snapshot of its own.
        !acts && records.iter().all(|item| !self.opens_turn(&item.turn_id))
    }

    /// Takes the observation into the group. What of it must be handled alone, after the group is
    /// stored, is given back.
    fn join(&mut self, group: &mut Group, mut observation: Observation) -> Option<Observation> {
        if !self.groupable(&observation) || group.goes_before(observation.partial.as_ref()) {
            return Some(observation);
        }
        self.observe_account(&observation);
        self.observe_activity(observation.activity.take(), observation.subagent.take());
        // Live text is stored nowhere. Of an item whose final state is in the group it is stale.
        if let Some(partial) = observation.partial.take().filter(|partial| !group.holds(&partial.item_id)) {
            self.stream(&partial);
        }
        let transcripts = &self.host.transcripts;
        let mut records = std::mem::take(&mut observation.records).into_iter();
        while let Some(mut item) = records.next() {
            if item.turn_id.is_empty() {
                let Some(turn) = self.active_turn() else { continue };
                item.turn_id = turn;
            }
            if !self.unlocked() {
                // As alone: a mark with no text says nothing.
                if cut_off(&item) {
                    continue;
                }
                strip(&mut item);
            }
            match transcripts.prepare_record(item, &[]) {
                Ok(change) => group.push(change),
                // It fails again, alone, and what follows it keeps its place.
                Err(item) => {
                    observation.records = std::iter::once(*item).chain(records).collect();
                    return Some(observation);
                }
            }
        }
        let mut updates = std::mem::take(&mut observation.updates).into_iter();
        while let Some(mut update) = updates.next() {
            if !self.unlocked() {
                strip(&mut update.after);
            }
            match transcripts.prepare_update(update.before, update.after, &[]) {
                Ok(change) => group.push(change),
                Err(refused) => {
                    (update.before, update.after) = *refused;
                    observation.updates = std::iter::once(update).chain(updates).collect();
                    return Some(observation);
                }
            }
        }
        None
    }

    async fn store_group(&mut self, group: Group) -> Result<(), Fault> {
        let Some(first) = group.changes.first() else { return Ok(()) };
        let op = if first.before.is_some() { "update_item" } else { "record_item" };
        let kind = first.item.kind;
        match self.host.transcripts.store_prepared(&self.info.id, self.sequence, group.changes).await {
            Ok(taken) => self.sequence += taken,
            Err(Unstored::Refused(changes, err)) if one_by_one(&err) => {
                for Prepared { item, before, .. } in changes {
                    match before {
                        None => self.record(item).await?,
                        Some(before) => self.persist_update(before, item).await?,
                    }
                }
            }
            Err(Unstored::Refused(_, err)) => return Err(Fault::write(op, kind.as_str(), &err)),
            // Stored: the failure asks the journal for its sequence again.
            Err(Unstored::Unpublished(err)) => return Err(Fault::write("publish_event", kind.as_str(), &err)),
        }
        Ok(())
    }
}
