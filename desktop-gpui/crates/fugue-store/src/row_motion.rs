//! Where the transcript's view goes and which rows fade in (FUG-559), with no GPUI.
//!
//! `Anchor` picks the row the view lands on: the last turn's user message when a session opens (as the frozen Electron
//! client does), and a message sent later, unless the reader has scrolled up. `RowEnter` knows which rows arrived live and when
//! each starts to fade in: rows that were there when the session opened, and rows an older page brings in front, never move.

use std::collections::{HashMap, HashSet};

use fugue_hostlink::pb::transcript::TranscriptRowRecord;

/// The row type of a user message in the host's projection.
const USER: &str = "user";

/// Where the view goes after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The top of this row, so what follows it grows below.
    Row(usize),
    /// The end of the transcript (a session with no user message).
    End,
    /// Nothing moves.
    Stay,
}

/// The index of the newest user row.
pub fn last_user_row(rows: &[TranscriptRowRecord]) -> Option<usize> {
    rows.iter().rposition(|row| row.r#type == USER)
}

#[derive(Default)]
pub struct Anchor {
    opened: bool,
    newest_user: Option<String>,
}

impl Anchor {
    /// Forgets the session (another one is shown).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The target after the rows changed. `ready` is the first window being held, `scrolled_up` whether the reader has
    /// left the tail. The first call with rows picks the last user message (or the end); a later user message is the new
    /// anchor unless the reader scrolled up, and a change that adds none moves nothing.
    pub fn on_rows(&mut self, rows: &[TranscriptRowRecord], ready: bool, scrolled_up: bool) -> Target {
        if !ready || rows.is_empty() {
            return Target::Stay;
        }
        let last = last_user_row(rows);
        let newest = last.map(|ix| rows[ix].item_id.clone());
        if !self.opened {
            self.opened = true;
            self.newest_user = newest;
            return last.map_or(Target::End, Target::Row);
        }
        match (last, newest) {
            (Some(ix), Some(id)) if self.newest_user.as_ref() != Some(&id) => {
                self.newest_user = Some(id);
                if scrolled_up {
                    Target::Stay
                } else {
                    Target::Row(ix)
                }
            }
            _ => Target::Stay,
        }
    }
}

/// How long one row takes to fade in.
pub const ENTER_MS: u64 = 160;
/// The gap between the starts of rows that arrive together.
pub const STAGGER_MS: u64 = 60;
/// The most rows that wait their turn; the rest of a burst shows at once.
pub const MAX_WAITING: u64 = 6;
/// How long an arrival stays claimable: a row the list draws a moment later still fades in, one scrolled to much later does not.
pub const WINDOW_MS: u64 = 1500;

/// A fade: it starts `delay_ms` after the row arrived and takes `ENTER_MS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fade {
    pub delay_ms: u64,
    /// Milliseconds since the row arrived.
    pub age_ms: u64,
}

impl Fade {
    /// How long the fade has left, delay included.
    pub fn remaining_ms(self) -> u64 {
        (self.delay_ms + ENTER_MS).saturating_sub(self.age_ms)
    }

    /// The row's opacity `elapsed_ms` after the fade was read: 0 while it waits, then up to 1.
    pub fn opacity_after(self, elapsed_ms: f32) -> f32 {
        ((self.age_ms as f32 + elapsed_ms - self.delay_ms as f32) / ENTER_MS as f32).clamp(0.0, 1.0)
    }
}

#[derive(Default)]
pub struct RowEnter {
    started: bool,
    seen: HashSet<String>,
    arrivals: HashMap<String, (u64, u64)>,
    next_start: u64,
}

impl RowEnter {
    /// The rows a session opened with: they are history and never move.
    pub fn baseline<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        *self = Self { started: true, ..Self::default() };
        self.seen.extend(keys.into_iter().map(str::to_owned));
    }

    /// Rows that came in front (an older page): seen, never animated.
    pub fn quiet<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        self.seen.extend(keys.into_iter().map(str::to_owned));
    }

    /// Rows that arrived live at `now_ms`; each one not seen before fades in, staggered, at most `MAX_WAITING` waiting.
    pub fn arrive<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>, now_ms: u64) {
        if !self.started {
            return;
        }
        self.arrivals.retain(|_, (at, delay)| now_ms.saturating_sub(*at + *delay) <= WINDOW_MS);
        for key in keys {
            if !self.seen.insert(key.to_owned()) {
                continue;
            }
            let start = now_ms.max(self.next_start);
            let delay = start - now_ms;
            if delay > MAX_WAITING * STAGGER_MS {
                continue;
            }
            self.next_start = start + STAGGER_MS;
            self.arrivals.insert(key.to_owned(), (now_ms, delay));
        }
    }

    /// The fade of a row at `now_ms`; `None` once it is over, for a row that never arrived live and for reduced motion.
    pub fn fade(&self, key: &str, now_ms: u64, reduced_motion: bool) -> Option<Fade> {
        if reduced_motion {
            return None;
        }
        let &(at, delay) = self.arrivals.get(key)?;
        let age_ms = now_ms.saturating_sub(at);
        (age_ms < delay + ENTER_MS && age_ms <= WINDOW_MS).then_some(Fade { delay_ms: delay, age_ms })
    }

    /// Whether any fade still runs at `now_ms` (the view asks for frames only then).
    pub fn animating(&self, now_ms: u64) -> bool {
        self.arrivals.values().any(|&(at, delay)| now_ms.saturating_sub(at) < delay + ENTER_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, item: &str) -> TranscriptRowRecord {
        TranscriptRowRecord { key: format!("k:{item}"), r#type: kind.into(), item_id: item.into(), ..Default::default() }
    }

    #[test]
    fn opening_lands_on_the_last_user_message() {
        let rows = [row("user", "u1"), row("assistant", "a1"), row("user", "u2"), row("assistant", "a2")];
        assert_eq!(Anchor::default().on_rows(&rows, true, false), Target::Row(2));
    }

    #[test]
    fn opening_without_a_user_message_goes_to_the_end() {
        assert_eq!(Anchor::default().on_rows(&[row("assistant", "a1")], true, false), Target::End);
    }

    #[test]
    fn nothing_moves_before_the_first_window_is_held() {
        let mut anchor = Anchor::default();
        assert_eq!(anchor.on_rows(&[], true, false), Target::Stay);
        assert_eq!(anchor.on_rows(&[row("user", "u1")], false, false), Target::Stay);
        assert_eq!(anchor.on_rows(&[row("user", "u1")], true, false), Target::Row(0));
    }

    #[test]
    fn a_sent_message_becomes_the_anchor_once() {
        let mut anchor = Anchor::default();
        let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
        anchor.on_rows(&rows, true, false);
        rows.push(row("user", "u2"));
        assert_eq!(anchor.on_rows(&rows, true, false), Target::Row(2));
        rows.push(row("assistant", "a2"));
        assert_eq!(anchor.on_rows(&rows, true, false), Target::Stay);
    }

    #[test]
    fn a_reader_who_scrolled_up_is_never_moved() {
        let mut anchor = Anchor::default();
        let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
        anchor.on_rows(&rows, true, true);
        rows.push(row("user", "u2"));
        assert_eq!(anchor.on_rows(&rows, true, true), Target::Stay);
        // The message was noticed: scrolling back down later does not bring it back as an anchor.
        assert_eq!(anchor.on_rows(&rows, true, false), Target::Stay);
    }

    #[test]
    fn rows_that_open_with_a_session_and_older_pages_never_fade() {
        let mut enter = RowEnter::default();
        enter.arrive(["early"], 0);
        assert_eq!(enter.fade("early", 0, false), None);
        enter.baseline(["a", "b"]);
        enter.quiet(["old1"]);
        enter.arrive(["a", "b", "old1"], 10);
        assert_eq!(enter.fade("a", 10, false), None);
        assert_eq!(enter.fade("old1", 10, false), None);
    }

    #[test]
    fn rows_that_arrive_together_start_a_stagger_apart_and_fade_for_a_moment() {
        let mut enter = RowEnter::default();
        enter.baseline(["a"]);
        enter.arrive(["a", "n1", "n2"], 1000);
        assert_eq!(enter.fade("n1", 1000, false), Some(Fade { delay_ms: 0, age_ms: 0 }));
        assert_eq!(enter.fade("n2", 1000, false), Some(Fade { delay_ms: STAGGER_MS, age_ms: 0 }));
        assert_eq!(enter.fade("n1", 1000 + ENTER_MS, false), None);
        assert!(enter.fade("n2", 1000 + ENTER_MS, false).is_some());
        assert!(enter.animating(1000 + ENTER_MS));
        assert!(!enter.animating(1000 + ENTER_MS + STAGGER_MS));
    }

    #[test]
    fn a_fade_waits_then_rises_to_full() {
        let fade = Fade { delay_ms: 60, age_ms: 10 };
        assert_eq!(fade.remaining_ms(), 60 + ENTER_MS - 10);
        assert_eq!(fade.opacity_after(0.0), 0.0);
        assert_eq!(fade.opacity_after(50.0), 0.0);
        assert!((fade.opacity_after(50.0 + ENTER_MS as f32 / 2.0) - 0.5).abs() < 1e-6);
        assert_eq!(fade.opacity_after(fade.remaining_ms() as f32), 1.0);
    }

    #[test]
    fn a_burst_waits_for_six_rows_and_shows_the_rest_at_once() {
        let mut enter = RowEnter::default();
        enter.baseline([]);
        let keys: Vec<String> = (0..10).map(|i| format!("r{i}")).collect();
        enter.arrive(keys.iter().map(String::as_str), 0);
        assert_eq!(keys.iter().filter(|k| enter.fade(k, 0, false).is_some()).count(), 7);
        assert_eq!(enter.fade("r9", 0, false), None);
    }

    #[test]
    fn a_row_arrives_once_and_reduced_motion_shows_it_at_once() {
        let mut enter = RowEnter::default();
        enter.baseline([]);
        enter.arrive(["n"], 0);
        assert_eq!(enter.fade("n", 0, true), None);
        enter.arrive(["n"], 5000);
        assert_eq!(enter.fade("n", 5000, false), None);
    }
}
