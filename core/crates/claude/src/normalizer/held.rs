//! Notices and quota figures that come while no turn is open. The store holds items of a turn
//! only, so they wait here, within a bound, for the next one, the vendor's own or the user's.
//! Later revisions are applied to what waits (`docs/ports.md`).

use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_vendor_contract::Observation;

use super::Normalizer;
use crate::limits::{MAX_HELD, MAX_HELD_BYTES};

#[derive(Default)]
pub(super) struct Held {
    /// In the order they came, each as a new item.
    items: Vec<Item>,
    /// The kinds of which something was pushed out since the last turn.
    lost: Vec<Kind>,
}

fn size(item: &Item) -> usize {
    match &item.content {
        Some(Content::Notice(c)) => c.text.len() + c.hook.len() + c.event.len() + c.outcome.len() + c.link.len(),
        _ => 0,
    }
}

/// Whether `item` is one that waits for a turn.
fn waits(item: &Item) -> bool {
    item.turn_id.is_empty() && matches!(item.kind, Kind::Notice | Kind::Quota)
}

fn window(item: &Item) -> Option<&str> {
    match &item.metadata {
        Some(Metadata::Quota(quota)) => Some(&quota.window),
        _ => None,
    }
}

impl Held {
    pub(super) fn bytes(&self) -> usize {
        self.items.iter().map(size).sum()
    }

    /// Only the newest figure of a quota window is of use.
    fn push(&mut self, item: Item) {
        if let Some(name) = window(&item) {
            self.items.retain(|held| window(held) != Some(name));
        }
        self.items.push(item);
    }

    /// Puts a later revision in place of what waits, which stays a new item.
    fn revise(&mut self, mut next: Item) {
        if let Some(held) = self.items.iter_mut().find(|held| held.id == next.id) {
            next.revision = held.revision;
            *held = next;
        }
    }

    /// Pushes out the oldest while over a bound and returns their ids. The first of a kind goes to
    /// `told`, with no turn, so that the host logs that it is dropped.
    fn trim(&mut self, told: &mut Vec<Item>) -> Vec<String> {
        let mut pushed = Vec::new();
        while self.items.len() > MAX_HELD || self.bytes() > MAX_HELD_BYTES {
            let item = self.items.remove(0);
            pushed.push(item.id.clone());
            if !self.lost.contains(&item.kind) {
                self.lost.push(item.kind);
                told.push(item);
            }
        }
        pushed
    }

    /// The first of each kind; nothing is left.
    fn one_of_each(&mut self) -> Vec<Item> {
        let mut kinds = Vec::new();
        let mut items = std::mem::take(&mut self.items);
        items.retain(|item| {
            let first = !kinds.contains(&item.kind);
            kinds.push(item.kind);
            first
        });
        items
    }
}

impl Normalizer {
    /// Takes out of `observation` what has no turn to stand in, and gives `turn`, when there is
    /// one, what waited for it, ahead of its own items.
    pub(super) fn settle(&mut self, observation: &mut Observation, turn: &str) {
        let (waiting, records): (Vec<_>, Vec<_>) = std::mem::take(&mut observation.records).into_iter().partition(waits);
        observation.records = records;
        waiting.into_iter().for_each(|item| self.held.push(item));
        for update in std::mem::take(&mut observation.updates) {
            if waits(&update.before) {
                self.held.revise(update.after);
            } else {
                observation.updates.push(update);
            }
        }
        for id in self.held.trim(&mut observation.records) {
            self.forget_notice(&id);
        }
        if turn.is_empty() {
            return;
        }
        self.held.lost.clear();
        let mut released = std::mem::take(&mut self.held.items);
        for item in &mut released {
            turn.clone_into(&mut item.turn_id);
            self.adopt(item);
        }
        released.append(&mut observation.records);
        observation.records = released;
    }

    /// The stream ended: what still waits goes to the last turn. With none, one item of each kind
    /// goes out without a turn, and the host logs that it is dropped.
    pub(super) fn settle_at_end(&mut self, observation: &mut Observation) {
        let mut turn = self.current_turn();
        if turn.is_empty() {
            turn.clone_from(&self.last_turn);
        }
        self.settle(observation, &turn);
        observation.records.extend(self.held.one_of_each());
    }

    /// A released item is what a later frame revises: with its turn, and as it is stored.
    fn adopt(&mut self, item: &Item) {
        let status = self.status.iter_mut().map(|(tracked, _)| tracked);
        let retry = self.retry.iter_mut().map(|(tracked, _)| tracked);
        let unsupported = self.unsupported.values_mut().map(|(tracked, _)| tracked);
        let tracked = status.chain(retry).chain(unsupported).chain(self.compacted.iter_mut());
        tracked.filter(|tracked| tracked.id == item.id).for_each(|tracked| tracked.clone_from(item));
    }

    /// An item pushed out is revised no more: a repeat makes a new one.
    fn forget_notice(&mut self, id: &str) {
        if self.status.as_ref().is_some_and(|(item, _)| item.id == id) {
            self.status = None;
        }
        if self.retry.as_ref().is_some_and(|(item, _)| item.id == id) {
            self.retry = None;
        }
        if self.compacted.as_ref().is_some_and(|item| item.id == id) {
            self.compacted = None;
        }
        self.unsupported.retain(|_, (item, _)| item.id != id);
    }
}
