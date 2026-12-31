//! The live part: new items at about 20 per second, the newest assistant reply growing token by token
//! at about 60 per second, and an optional automatic scroll for reproducible frame-time runs.
//!
//! Timers use GPUI's executor and are owned by the view, so closing the window drops them.

use std::time::{Duration, Instant};

use gpui::{Context, SharedString};

use crate::env::env_flag;
use crate::generator::{token_ends, Mix};
use crate::items::Kind;
use crate::transcript::{Transcript, HISTORY};

const ITEMS_PER_SEC: f64 = 20.0;
const TOKENS_PER_SEC: f64 = 60.0;
const TICK: Duration = Duration::from_millis(8);
/// The automatic scroll covers this band of rows, one row per frame, bouncing between the ends.
const SWEEP: (usize, usize) = (1_500, 8_500);

/// Runtime switches, all read from the environment so a measurement run needs no code change.
pub struct StreamConfig {
    /// `FUGUE_STREAM=0` turns streaming off, for the idle measurements.
    pub stream: bool,
    /// `FUGUE_AUTOSCROLL=1` sweeps the list instead of following the tail.
    pub autoscroll: bool,
    /// `FUGUE_STREAM_CAP=1` drops the oldest item per arrival, so a long run holds the item count
    /// constant and memory growth can only be a leak, not new data.
    pub cap: bool,
}

impl StreamConfig {
    pub fn from_env() -> Self {
        Self {
            stream: env_flag("FUGUE_STREAM", true),
            autoscroll: env_flag("FUGUE_AUTOSCROLL", false),
            cap: env_flag("FUGUE_STREAM_CAP", false),
        }
    }
}

/// The assistant reply currently being revealed.
pub struct Growing {
    pub(crate) id: u64,
    full: SharedString,
    ends: Vec<usize>,
    revealed: usize,
}

impl Growing {
    fn visible(&self) -> SharedString {
        match self.revealed.checked_sub(1).and_then(|i| self.ends.get(i)) {
            Some(&end) => SharedString::from(self.full[..end].to_owned()),
            None => SharedString::default(),
        }
    }

    fn done(&self) -> bool {
        self.revealed >= self.ends.len()
    }
}

impl Transcript {
    pub(crate) fn start_timers(&mut self, cx: &mut Context<Self>) {
        if self.config.stream {
            let task = cx.spawn(async move |this, cx| {
                let start = Instant::now();
                let (mut items_sent, mut tokens_sent) = (0u64, 0u64);
                loop {
                    cx.background_executor().timer(TICK).await;
                    let secs = start.elapsed().as_secs_f64();
                    // Targets come from elapsed time, so a slow frame is caught up rather than lost.
                    let items = (secs * ITEMS_PER_SEC) as u64 - items_sent;
                    let tokens = (secs * TOKENS_PER_SEC) as u64 - tokens_sent;
                    items_sent += items;
                    tokens_sent += tokens;
                    if items + tokens == 0 {
                        continue;
                    }
                    if this.update(cx, |t, cx| t.advance(items as usize, tokens as usize, cx)).is_err() {
                        break;
                    }
                }
            });
            self.timers.push(task);
        }
        if self.config.autoscroll {
            let task = cx.spawn(async move |this, cx| {
                let (mut row, mut down) = (SWEEP.1, false);
                loop {
                    cx.background_executor().timer(TICK * 2).await;
                    let scrolled = this.update(cx, |t, cx| t.scroller.update(cx, |s, cx| s.scroll_to_item(row, cx)));
                    if scrolled.is_err() {
                        break;
                    }
                    if row <= SWEEP.0 || row >= SWEEP.1 {
                        down = row <= SWEEP.0;
                    }
                    row = if down { row + 1 } else { row - 1 };
                }
            });
            self.timers.push(task);
        }
    }

    fn advance(&mut self, new_items: usize, tokens: usize, cx: &mut Context<Self>) {
        for _ in 0..new_items {
            let mut item = self.generator.next(Mix::Live);
            if let Kind::Assistant(full) = &item.kind {
                self.finish_growing();
                let growing = Growing { id: item.id, full: full.clone(), ends: token_ends(full), revealed: 1 };
                item.kind = Kind::Assistant(growing.visible());
                self.growing = Some(growing);
            }
            self.items.push(item);
        }
        let grown = self.reveal(tokens);
        let dropped = if self.config.cap { self.items.len().saturating_sub(HISTORY) } else { 0 };
        self.items.drain(..dropped);
        let held = self.hold.pin(&self.scroller, cx);
        self.scroller.update(cx, |scroller, cx| {
            if new_items > 0 {
                scroller.append(new_items, cx);
            }
            if dropped > 0 {
                scroller.splice(0..dropped, 0, cx);
            }
            if let Some(ix) = grown.and_then(|id| self.items.iter().rposition(|item| item.id == id)) {
                scroller.remeasure_items(ix..ix + 1, cx);
            }
        });
        if held {
            self.hold.moved(&self.scroller, cx);
        }
        cx.notify();
    }

    /// Reveals up to `tokens` more tokens; returns the id of the item that changed.
    fn reveal(&mut self, tokens: usize) -> Option<u64> {
        let growing = self.growing.as_mut()?;
        growing.revealed = (growing.revealed + tokens).min(growing.ends.len());
        let (id, text) = (growing.id, growing.visible());
        if growing.done() {
            self.growing = None;
        }
        let item = self.items.iter_mut().rev().find(|item| item.id == id)?;
        item.kind = Kind::Assistant(text);
        Some(id)
    }

    /// A newer reply arrived: the old one stops growing and shows in full.
    fn finish_growing(&mut self) {
        let Some(growing) = self.growing.take() else { return };
        if let Some(item) = self.items.iter_mut().rev().find(|item| item.id == growing.id) {
            item.kind = Kind::Assistant(growing.full);
        }
    }
}
