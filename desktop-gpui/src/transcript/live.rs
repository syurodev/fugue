//! The transcript of a real host session: the newest page, older pages as the reader scrolls up, and
//! live items from the `transcript:<session>` topic, merged into one list ordered by sequence.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, px, Context, IntoElement};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use super::generator::Generator;
use super::map;
use super::model::Item;
use super::view::Transcript;
use crate::hostlink::{Command, Entry, Handle, Live};
use crate::theme::Tokens;
use crate::widgets::{lucide, ICON_SM};

/// A row painted this close to the top starts the next older page.
pub const NEAR_TOP_ROWS: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    NoSession,
    Loading,
    Ready,
    Failed,
}

pub struct LiveState {
    handle: Handle,
    session_id: Option<String>,
    phase: Phase,
    has_more: bool,
    loading_older: bool,
    /// The host holds content back because the vault is locked.
    pub(super) locked: bool,
    /// Where each loaded item sits (sequence) and the revision it was drawn at, by item id. The host can
    /// move an open item to a new sequence when it becomes durable, so identity is the item id.
    known: HashMap<String, (u64, u64)>,
    selected_at: Option<Instant>,
}

impl LiveState {
    /// What replaces the list while there is nothing to list.
    pub fn message(&self, empty: bool) -> Option<&'static str> {
        match self.phase {
            Phase::NoSession => Some("Select a session to read its transcript."),
            Phase::Loading if empty => Some("Loading the transcript..."),
            Phase::Failed => Some("The transcript could not be read."),
            Phase::Ready if empty => Some("Nothing in this session yet."),
            Phase::Loading | Phase::Ready => None,
        }
    }
}

pub fn centered(text: &'static str, cx: &gpui::App) -> impl IntoElement {
    div().size_full().flex().items_center().justify_center().text_size(px(13.0)).text_color(Tokens::of(cx).fg_muted).child(text)
}

pub fn locked_banner(cx: &gpui::App) -> impl IntoElement {
    let t = Tokens::of(cx);
    h_flex()
        .flex_shrink_0()
        .mx_4()
        .mt_3()
        .px_3()
        .py_2()
        .gap_2()
        .items_center()
        .rounded(px(crate::theme::RADIUS_MD))
        .bg(t.tone_warning.bg)
        .text_color(t.tone_warning.fg)
        .text_size(px(12.0))
        .child(lucide(Lucide::Lock, ICON_SM, cx))
        .child("The vault is locked. Unlock in the Electron app to read this transcript.")
}

impl Transcript {
    pub fn live(handle: Handle, cx: &mut Context<Self>) -> Self {
        let state = LiveState {
            handle,
            session_id: None,
            phase: Phase::NoSession,
            has_more: false,
            loading_older: false,
            locked: false,
            known: HashMap::new(),
            selected_at: None,
        };
        Self::build(Vec::new(), Generator::new(), Some(state), cx)
    }

    /// Shows another session (or none): the list empties and the host is asked for its newest page.
    pub fn select(&mut self, session_id: Option<String>, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        if live.session_id == session_id {
            return;
        }
        live.session_id = session_id.clone();
        live.phase = if session_id.is_some() { Phase::Loading } else { Phase::NoSession };
        live.has_more = false;
        live.loading_older = false;
        live.locked = false;
        live.known.clear();
        live.selected_at = Some(Instant::now());
        if let Some(id) = session_id {
            live.handle.send(Command::Select(id));
        }
        self.items.clear();
        self.expanded.clear();
        self.scroller.update(cx, |scroller, cx| scroller.reset(0, cx));
        cx.notify();
    }

    /// Reads the next older page, once at a time and only while the host has more.
    pub(super) fn request_older(&mut self, cx: &mut Context<Self>) {
        let (Some(live), Some(first)) = (self.live.as_mut(), self.items.first()) else { return };
        let Some(session_id) = live.session_id.clone() else { return };
        if live.phase != Phase::Ready || !live.has_more || live.loading_older {
            return;
        }
        live.loading_older = true;
        live.handle.send(Command::LoadOlder { session_id, before_sequence: first.id });
        cx.notify();
    }

    pub fn apply_page(
        &mut self,
        session_id: &str,
        before: u64,
        entries: Vec<Entry>,
        has_more: bool,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self.live.as_mut().filter(|l| l.session_id.as_deref() == Some(session_id)) else { return };
        let perf = crate::perf::enabled();
        if before == 0 {
            live.phase = Phase::Ready;
            // A newest page that arrives ends any older-page read that was waiting on a lost link.
            live.loading_older = false;
            if perf {
                let since = live.selected_at.map_or(0, |t| t.elapsed().as_millis());
                eprintln!("first page: {} items, host round trip {} ms, select to applied {since} ms", entries.len(), took.as_millis());
            }
        } else {
            live.loading_older = false;
            if perf {
                eprintln!("older page: {} items, host round trip {} ms, more: {has_more}", entries.len(), took.as_millis());
            }
        }
        live.has_more = has_more;
        if entries.iter().any(|e| e.content_locked) {
            live.locked = true;
        }
        let follow = before == 0 && self.items.is_empty();
        self.merge(entries, cx);
        if follow {
            self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
        }
        cx.notify();
    }

    /// The page read failed: the first page leaves an error, an older one just stops asking.
    pub fn page_failed(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut().filter(|l| l.session_id.as_deref() == Some(session_id)) else { return };
        if live.phase == Phase::Loading {
            live.phase = Phase::Failed;
        }
        live.has_more = false;
        live.loading_older = false;
        cx.notify();
    }

    pub fn apply_live(&mut self, session_id: &str, change: Live, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut().filter(|l| l.session_id.as_deref() == Some(session_id)) else { return };
        let entries = match change {
            Live::Snapshot { entries, content_locked } => {
                live.locked = content_locked;
                entries
            }
            Live::Item(entry) => vec![*entry],
        };
        self.merge(entries, cx);
        cx.notify();
    }

    /// Puts entries into the list by sequence. An item already shown is replaced in place when its
    /// revision is not older, and moved when the host gave it a new sequence; a new one is inserted. The
    /// common shapes (first page into an empty list, an older page above everything, new items below)
    /// are one splice each.
    fn merge(&mut self, mut entries: Vec<Entry>, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        entries.sort_by_key(|e| e.sequence);
        let mut fresh: Vec<Item> = Vec::new();
        for entry in entries {
            let item = map::item(&entry);
            match live.known.get(&entry.item_id).copied() {
                Some((_, revision)) if entry.revision < revision => continue,
                Some((sequence, _)) if sequence == entry.sequence => {
                    if let Ok(ix) = self.items.binary_search_by_key(&sequence, |i| i.id) {
                        self.items[ix] = item;
                        self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(ix..ix + 1, cx));
                    }
                    live.known.insert(entry.item_id, (sequence, entry.revision));
                    continue;
                }
                Some((sequence, _)) => {
                    if let Ok(ix) = self.items.binary_search_by_key(&sequence, |i| i.id) {
                        self.items.remove(ix);
                        self.scroller.update(cx, |scroller, cx| scroller.splice(ix..ix + 1, 0, cx));
                    }
                }
                None => {}
            }
            live.known.insert(entry.item_id, (entry.sequence, entry.revision));
            fresh.push(item);
        }
        if fresh.is_empty() {
            return;
        }
        let count = fresh.len();
        let (first, last) = (self.items.first().map(|i| i.id), self.items.last().map(|i| i.id));
        if self.items.is_empty() {
            self.items = fresh;
            self.scroller.update(cx, |scroller, cx| scroller.reset(count, cx));
        } else if last.is_some_and(|last| fresh[0].id > last) {
            self.items.extend(fresh);
            self.scroller.update(cx, |scroller, cx| scroller.append(count, cx));
        } else if first.is_some_and(|first| fresh[count - 1].id < first) {
            self.items.splice(0..0, fresh);
            self.scroller.update(cx, |scroller, cx| scroller.prepend(count, cx));
        } else {
            for item in fresh {
                let ix = self.items.partition_point(|i| i.id < item.id);
                self.items.insert(ix, item);
                self.scroller.update(cx, |scroller, cx| scroller.splice(ix..ix, 1, cx));
            }
        }
    }
}
