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
    /// As `Row`, for a message that was just sent: it stays there with room under it (FUG-656).
    Sent(usize),
    /// The end of the transcript (a session with no user message).
    End,
    /// Nothing moves.
    Stay,
}

/// The index of the newest user row.
pub fn last_user_row(rows: &[TranscriptRowRecord]) -> Option<usize> {
    rows.iter().rposition(|row| row.r#type == USER)
}

/// Where the view's top is: the row and how far into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Top {
    pub item_ix: usize,
    pub offset: f32,
}

/// What the view reports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub top: Top,
    pub following_tail: bool,
}

#[derive(Default)]
pub struct Anchor {
    opened: bool,
    /// The user messages already met: a message is new only when its id was never in the list before.
    seen: HashSet<String>,
    /// Where the app itself left the view after it moved it to an anchor.
    parked: Option<Top>,
    /// The message just sent goes into the turn that runs.
    steered: bool,
}

impl Anchor {
    /// Forgets the session (another one is shown).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The view was moved to an anchor and now stands at `top`: staying there is not the reader scrolling up.
    pub fn parked(&mut self, top: Top) {
        self.parked = Some(top);
    }

    /// What the composer is about to send goes into the running turn, or does not.
    pub fn expect_steered(&mut self, steered: bool) {
        self.steered = steered;
    }

    /// `gone` rows went from the front: the parked place names its row by the new index.
    pub fn dropped(&mut self, gone: usize) {
        self.parked = self.parked.map(|at| Top { item_ix: at.item_ix.saturating_sub(gone), ..at });
    }

    /// The reader has left the tail on their own: the view is not following it and is not where the app parked it.
    fn scrolled_up(&self, view: View) -> bool {
        let at_park = self.parked.is_some_and(|p| p.item_ix == view.top.item_ix && (p.offset - view.top.offset).abs() < 1.0);
        !view.following_tail && !at_park
    }

    /// The target after the rows changed. `ready` is the first window being held. The first call with rows picks the last
    /// user message (or the end); a user message not met before is the new anchor unless the reader scrolled up, and a
    /// change that adds none moves nothing (a window that was trimmed or replaced never goes back to an older message).
    pub fn on_rows(&mut self, rows: &[TranscriptRowRecord], ready: bool, view: View) -> Target {
        if !ready || rows.is_empty() {
            // A session with nothing in it yet is open all the same: its first message is a sent one.
            self.opened |= ready;
            return Target::Stay;
        }
        let last = last_user_row(rows);
        let fresh = last.filter(|&ix| !self.seen.contains(&rows[ix].item_id));
        self.seen.extend(rows.iter().filter(|r| r.r#type == USER).map(|r| r.item_id.clone()));
        if !self.opened {
            self.opened = true;
            return last.map_or(Target::End, Target::Row);
        }
        let Some(ix) = fresh else { return Target::Stay };
        let steered = std::mem::take(&mut self.steered);
        if self.scrolled_up(view) {
            Target::Stay
        } else if steered {
            // It stands under the answer that was being written, which goes on above it, and the reply comes under it.
            Target::End
        } else {
            Target::Sent(ix)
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
    /// The length of the animation that carries the fade: the wait, then the rise. It is the same on every frame of a row.
    pub fn total_ms(self) -> u64 {
        self.delay_ms + ENTER_MS
    }

    /// The row's opacity `t` (0 to 1) of the way through `total_ms`: 0 while it waits, then up to 1.
    pub fn opacity(self, t: f32) -> f32 {
        ((t * self.total_ms() as f32 - self.delay_ms as f32) / ENTER_MS as f32).clamp(0.0, 1.0)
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

    /// As `arrive`, with no turns: every new key fades from now. For a list, where rows still waiting their turn would
    /// leave holes among the ones already shown (FUG-574).
    pub fn arrive_together<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>, now_ms: u64) {
        if !self.started {
            return;
        }
        self.arrivals.retain(|_, (at, delay)| now_ms.saturating_sub(*at + *delay) <= WINDOW_MS);
        for key in keys {
            if self.seen.insert(key.to_owned()) {
                self.arrivals.insert(key.to_owned(), (now_ms, 0));
            }
        }
    }

    /// How many keys are remembered.
    pub fn seen_len(&self) -> usize {
        self.seen.len()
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
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_TAIL: View = View { top: Top { item_ix: 0, offset: 0.0 }, following_tail: true };
    /// Not following the tail and standing somewhere nobody parked.
    const UP: View = View { top: Top { item_ix: 1, offset: 0.0 }, following_tail: false };

    fn row(kind: &str, item: &str) -> TranscriptRowRecord {
        TranscriptRowRecord { key: format!("k:{item}"), r#type: kind.into(), item_id: item.into(), ..Default::default() }
    }

    #[test]
    fn opening_lands_on_the_last_user_message() {
        let rows = [row("user", "u1"), row("assistant", "a1"), row("user", "u2"), row("assistant", "a2")];
        assert_eq!(Anchor::default().on_rows(&rows, true, AT_TAIL), Target::Row(2));
    }

    #[test]
    fn opening_without_a_user_message_goes_to_the_end() {
        assert_eq!(Anchor::default().on_rows(&[row("assistant", "a1")], true, AT_TAIL), Target::End);
    }

    #[test]
    fn nothing_moves_before_the_first_window_is_held() {
        let mut anchor = Anchor::default();
        assert_eq!(anchor.on_rows(&[], false, AT_TAIL), Target::Stay);
        assert_eq!(anchor.on_rows(&[row("user", "u1")], false, AT_TAIL), Target::Stay);
        assert_eq!(anchor.on_rows(&[row("user", "u1")], true, AT_TAIL), Target::Row(0));
    }

    #[test]
    fn the_first_message_of_an_empty_session_is_a_sent_one() {
        let mut anchor = Anchor::default();
        assert_eq!(anchor.on_rows(&[], true, AT_TAIL), Target::Stay);
        assert_eq!(anchor.on_rows(&[row("user", "u1")], true, AT_TAIL), Target::Sent(0));
    }

    #[test]
    fn a_sent_message_becomes_the_anchor_once() {
        let mut anchor = Anchor::default();
        let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
        anchor.on_rows(&rows, true, AT_TAIL);
        rows.push(row("user", "u2"));
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(2));
        rows.push(row("assistant", "a2"));
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Stay);
    }

    #[test]
    fn a_message_steered_into_the_running_turn_is_followed_at_the_end() {
        let mut anchor = Anchor::default();
        let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
        anchor.on_rows(&rows, true, AT_TAIL);
        anchor.expect_steered(true);
        // The answer goes on growing before the message is a row.
        rows.push(row("assistant", "a2"));
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Stay);
        rows.push(row("user", "u2"));
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::End);
        // The next one starts a turn and lands near the top again.
        rows.push(row("user", "u3"));
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(4));
        anchor.expect_steered(true);
        anchor.expect_steered(false);
        rows.push(row("user", "u4"));
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(5));
    }

    #[test]
    fn a_reader_who_scrolled_up_is_not_moved_by_a_steered_message() {
        let mut anchor = Anchor::default();
        let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
        anchor.on_rows(&rows, true, UP);
        anchor.expect_steered(true);
        rows.push(row("user", "u2"));
        assert_eq!(anchor.on_rows(&rows, true, UP), Target::Stay);
    }

    #[test]
    fn a_reader_who_scrolled_up_is_never_moved() {
        let mut anchor = Anchor::default();
        let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
        anchor.on_rows(&rows, true, UP);
        rows.push(row("user", "u2"));
        assert_eq!(anchor.on_rows(&rows, true, UP), Target::Stay);
        // The message was noticed: scrolling back down later does not bring it back as an anchor.
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Stay);
    }

    #[test]
    fn a_second_message_is_anchored_while_the_view_stays_parked_at_the_first() {
        let mut anchor = Anchor::default();
        let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
        anchor.on_rows(&rows, true, AT_TAIL);
        rows.push(row("user", "u2"));
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(2));
        // The app parked the view there, so it no longer follows the tail but nobody scrolled.
        let parked = Top { item_ix: 2, offset: 0.0 };
        anchor.parked(parked);
        rows.extend([row("assistant", "a2"), row("user", "u3")]);
        let view = View { top: parked, following_tail: false };
        assert_eq!(anchor.on_rows(&rows, true, view), Target::Sent(4));
        // Once the reader scrolls away from the parked place, nothing moves them.
        anchor.parked(parked);
        rows.push(row("user", "u4"));
        let away = View { top: Top { item_ix: 0, offset: 30.0 }, following_tail: false };
        assert_eq!(anchor.on_rows(&rows, true, away), Target::Stay);
    }

    #[test]
    fn a_trimmed_or_replaced_window_never_goes_back_to_an_older_message() {
        let mut anchor = Anchor::default();
        let rows = vec![row("user", "u1"), row("assistant", "a1"), row("user", "u2")];
        anchor.on_rows(&rows, true, AT_TAIL);
        // The newest user row is gone for a moment (a window replaced by a shorter one): the older one is not new.
        assert_eq!(anchor.on_rows(&rows[..2], true, AT_TAIL), Target::Stay);
        assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Stay);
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
    }

    #[test]
    fn a_fade_waits_then_rises_to_full_over_a_constant_length() {
        let early = Fade { delay_ms: 60, age_ms: 0 };
        let late = Fade { delay_ms: 60, age_ms: 100 };
        assert_eq!(early.total_ms(), late.total_ms());
        assert_eq!(early.opacity(0.0), 0.0);
        let waited = 60.0 / early.total_ms() as f32;
        assert_eq!(early.opacity(waited), 0.0);
        assert!((early.opacity(waited + 0.5 * ENTER_MS as f32 / early.total_ms() as f32) - 0.5).abs() < 1e-5);
        assert_eq!(early.opacity(1.0), 1.0);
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
