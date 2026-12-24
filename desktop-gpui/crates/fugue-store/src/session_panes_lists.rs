//! The bounded per-session lists of `session_panes.rs`.

use super::Panes;

impl Panes {
    /// A first send handed on for a pane that was not made at once is not repeated by itself later: by then the host
    /// may have forgotten the first one. The repeat by hand stays.
    pub(super) fn drop_adopted_sends(&mut self) {
        for retry in self.handoffs.iter_mut().filter_map(|(_, h)| h.retry.as_mut()) {
            retry.send_now = None;
        }
    }
}

/// The most entries `kept` and `handoffs` hold: the oldest goes first, so a session that is never shown again does
/// not hold its text for the life of the window.
pub(super) const MAX_KEPT: usize = 32;

pub(super) fn put<T>(list: &mut Vec<(String, T)>, id: &str, value: T) {
    take(list, id);
    list.push((id.to_owned(), value));
    if list.len() > MAX_KEPT {
        list.remove(0);
    }
}

pub(super) fn take<T>(list: &mut Vec<(String, T)>, id: &str) -> Option<T> {
    let at = list.iter().position(|(key, _)| key == id)?;
    Some(list.remove(at).1)
}

/// The ids without empty ones and without repeats, in the order given.
pub(super) fn distinct(ids: &[String]) -> Vec<String> {
    let mut set: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        if !id.is_empty() && !set.contains(id) {
            set.push(id.clone());
        }
    }
    set
}
