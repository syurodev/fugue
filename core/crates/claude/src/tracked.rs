//! The bounded collections of the stream state.

use std::collections::{HashMap, HashSet, VecDeque};

use fugue_transcript::{Content, Item};

use crate::limits::{MAX_TRACKED_BYTES, MAX_TRACKED_ITEMS};

/// A map that forgets its oldest key beyond `cap`.
pub(crate) struct Recent<V> {
    cap: usize,
    map: HashMap<String, V>,
    order: VecDeque<String>,
}

impl<V> Recent<V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self { cap, map: HashMap::new(), order: VecDeque::new() }
    }

    pub(crate) fn insert(&mut self, key: &str, value: V) {
        if self.map.insert(key.to_owned(), value).is_none() {
            self.order.push_back(key.to_owned());
            while self.order.len() > self.cap {
                if let Some(oldest) = self.order.pop_front() {
                    self.map.remove(&oldest);
                }
            }
        }
    }

    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        self.map.get_mut(key)
    }

    pub(crate) fn take(&mut self, key: &str) -> Option<V> {
        let value = self.map.remove(key)?;
        self.order.retain(|k| k != key);
        Some(value)
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

fn size(item: &Item) -> usize {
    match &item.content {
        Some(Content::ToolCall(c)) => c.title.len() + c.input.len() + c.output.len(),
        Some(Content::Subagent(c)) => c.name.len() + c.description.len() + c.result.len(),
        Some(Content::Plan(c)) => c.steps.iter().map(String::len).sum(),
        _ => 0,
    }
}

/// The items a later frame may still name, bounded by count and by bytes.
#[derive(Default)]
pub(crate) struct Items {
    map: HashMap<String, Item>,
    bytes: usize,
}

impl Items {
    pub(crate) fn get(&self, id: &str) -> Option<&Item> {
        self.map.get(id)
    }

    /// Tracks or replaces an item. A new one over a bound is not tracked: a later frame that names
    /// it is reported as unsupported.
    pub(crate) fn put(&mut self, item: Item) {
        let added = size(&item);
        let known = self.map.get(&item.id).map(size);
        if known.is_none() && (self.map.len() >= MAX_TRACKED_ITEMS || self.bytes.saturating_add(added) > MAX_TRACKED_BYTES) {
            return;
        }
        self.bytes = self.bytes.saturating_sub(known.unwrap_or(0)).saturating_add(added);
        self.map.insert(item.id.clone(), item);
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<Item> {
        let item = self.map.remove(id)?;
        self.bytes = self.bytes.saturating_sub(size(&item));
        Some(item)
    }

    pub(crate) fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.map.keys().cloned().collect();
        ids.sort_unstable();
        ids
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

/// Released ids in release order.
#[derive(Default)]
pub(crate) struct Released {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl Released {
    pub(crate) fn add(&mut self, id: &str) {
        if !self.set.insert(id.to_owned()) {
            return;
        }
        self.order.push_back(id.to_owned());
        if self.order.len() > crate::limits::MAX_RELEASED {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            }
        }
    }

    pub(crate) fn has(&self, id: &str) -> bool {
        self.set.contains(id)
    }
}
