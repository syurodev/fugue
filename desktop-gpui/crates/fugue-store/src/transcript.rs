//! The transcript model: the items of the synthetic demo list or the rows of a real host session, the scroll
//! state that tracks them and the expanded set. The view that draws it is in
//! `fugue-module-session`; the live half is in `live.rs`, the synthetic half in `stream.rs`.

use std::collections::HashSet;

use fugue_hostlink::pb::transcript::TranscriptRowRecord;
use fugue_hostlink::PullRequest;

use gpui::prelude::*;
use gpui::{px, Context, Entity, Task};
use gpui_component::message_scroller::MessageScrollerState;

use crate::env::{env_flag, full_load, LOAD_DIFF_LINES, LOAD_DIFF_SESSION, LOAD_QUIET_HISTORY, LOAD_STREAMING_SESSION};
use crate::generator::Generator;
use crate::hold::Hold;
use crate::items::Item;
use crate::live::LiveState;
use crate::live_turn::LiveTurn;
use crate::row_motion::{Anchor, Fade, RowEnter};
use crate::shimmer::Hush;
use crate::stream::{Growing, StreamConfig};
use crate::transcript_actions::ActionState;

/// A rough row height, so the scrollbar is sized for the whole history before rows are measured.
const ESTIMATED_ROW: f32 = 96.0;
pub const HISTORY: usize = 10_000;

pub struct Transcript {
    pub(crate) items: Vec<Item>,
    pub(crate) scroller: Entity<MessageScrollerState>,
    pub(crate) generator: Generator,
    pub(crate) growing: Option<Growing>,
    pub(crate) config: StreamConfig,
    pub(crate) expanded: HashSet<u64>,
    /// Set when the list shows a real host session; the synthetic generator and its timers are then idle.
    pub(crate) live: Option<LiveState>,
    /// Dropping a task cancels it, so the timers stop with the view (and therefore with the window).
    pub(crate) timers: Vec<Task<()>>,
    /// "Copied" states and their timers (FUG-551).
    pub(crate) actions: ActionState,
    /// Where the view lands when a session opens or a message is sent, and which rows fade in (FUG-559).
    pub(crate) anchor: Anchor,
    pub(crate) enter: RowEnter,
    /// The place a press at the end of the list keeps (FUG-644).
    pub(crate) hold: Hold,
    pub(crate) back: crate::landing::Back,
    /// The key of the row the view was sent to and that has not been drawn there yet (FUG-645).
    pub(crate) landing: Option<String>,
    /// The view the app is moving stood where the app had left it.
    pub(crate) unscrolled: bool,
    /// The empty room under a message that was just sent (FUG-656).
    pub(crate) room: Option<std::rc::Rc<crate::room::Room>>,
    /// What the host says about the running turn.
    pub(crate) turn: Option<LiveTurn>,
    /// The starts and ends of turns so far.
    turns: u64,
    /// The host's last words about the running turn, kept until it ends: its label goes a moment before the row that
    /// takes their place is here, and also when what it was said for is dropped again (FUG-711).
    pub(crate) words: String,
    /// The session was last told as working: false until it has said so.
    pub(crate) seen_working: bool,
    /// The key of the last row held while no turn ran: it and what stands above are of turns that have ended.
    pub(crate) rested: Option<String>,
    /// What makes "running" untrue or idle, so nothing shimmers (FUG-706).
    pub(crate) hush: Hush,
    /// The step the scripted turn played last (FUG-643); `None` outside that demo.
    pub(crate) demo_step: Option<&'static str>,
    /// The session's pull requests, for the rows that name one (FUG-717).
    pub(crate) pulls: Vec<PullRequest>,
}

impl Transcript {
    /// The FUG-380 synthetic transcript (`FUGUE_DEMO=1`).
    pub fn demo(cx: &mut Context<Self>) -> Self {
        if env_flag("FUGUE_DEMO_ROWS", false) {
            return Self::demo_host_rows("demo", cx);
        }
        let mut generator = Generator::new();
        let items = generator.history(HISTORY);
        let mut this = Self::build(items, generator, None, cx);
        this.start_timers(cx);
        this
    }

    /// The synthetic transcript of one demo session: the same generator, seeded by the session's id, so two sessions
    /// shown side by side read differently. Demo only.
    pub fn demo_for(session_id: &str, cx: &mut Context<Self>) -> Self {
        if let Some(reader) = crate::env::demo_reader() {
            return Self::demo_turn(session_id, reader, cx);
        }
        if env_flag("FUGUE_DEMO_ROWS", false) {
            return Self::demo_host_rows(session_id, cx);
        }
        let mut generator = Generator::for_key(session_id);
        // The ES-E01 full-load state (`FUGUE_LOAD=full`): one session streams 10,000 items, the others hold a short
        // quiet history, and one of them ends in a large diff.
        let quiet = full_load() && session_id != LOAD_STREAMING_SESSION;
        let mut items = generator.history(if quiet { LOAD_QUIET_HISTORY } else { HISTORY });
        if quiet && session_id == LOAD_DIFF_SESSION {
            items.push(generator.large_diff(LOAD_DIFF_LINES));
        }
        let mut this = Self::build(items, generator, None, cx);
        if quiet {
            this.config.stream = false;
        }
        this.start_timers(cx);
        this
    }

    pub(crate) fn build(items: Vec<Item>, generator: Generator, live: Option<LiveState>, cx: &mut Context<Self>) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(items.len(), cx).with_uniform_item_height(px(ESTIMATED_ROW)));
        cx.observe(&scroller, |_, _, cx| cx.notify()).detach();
        crate::zoomed::remeasure_on_zoom(&scroller, cx);
        Self {
            items,
            scroller,
            generator,
            growing: None,
            config: StreamConfig::from_env(),
            expanded: HashSet::new(),
            live,
            timers: Vec::new(),
            actions: ActionState::default(),
            anchor: Anchor::default(),
            enter: RowEnter::default(),
            hold: Hold::default(),
            back: Default::default(),
            landing: None,
            unscrolled: false,
            room: None,
            turn: None,
            turns: 0,
            words: String::new(),
            seen_working: false,
            rested: None,
            hush: Hush::default(),
            demo_step: None,
            pulls: Vec::new(),
        }
    }

    /// Appends the user's message and follows the tail again, as sending does in a chat.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) {
        // A live session has no way to send yet; only the demo list takes a local message.
        if self.live.is_some() {
            return;
        }
        let item = self.generator.user(text);
        self.items.push(item);
        self.scroller.update(cx, |scroller, cx| {
            scroller.append(1, cx);
            scroller.scroll_to_end(cx);
        });
        cx.notify();
    }

    /// Whether the text of the demo's item `id` is still being written.
    pub fn is_growing(&self, id: u64) -> bool {
        self.growing.as_ref().is_some_and(|growing| growing.id == id)
    }

    pub fn toggle(&mut self, id: u64, cx: &mut Context<Self>) {
        let opened = !self.expanded.remove(&id);
        if opened {
            self.expanded.insert(id);
        }
        if let Some(ix) = self.items.iter().rposition(|item| item.id == id) {
            self.toggled(ix, opened, cx);
        }
        cx.notify();
    }

    /// The items in list order; ids are sequences in a live session.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn is_expanded(&self, id: u64) -> bool {
        self.expanded.contains(&id)
    }

    /// The session whose rows are shown, if a real host's session is open.
    pub fn open_session(&self) -> Option<&str> {
        self.live.as_ref().and_then(|live| live.rows.session())
    }

    /// The scroll state the view hands to the Kit `MessageScroller`.
    pub fn scroller(&self) -> &Entity<MessageScrollerState> {
        &self.scroller
    }

    /// What replaces the list while there is nothing to list (live sessions only).
    pub fn message(&self) -> Option<&'static str> {
        self.live.as_ref().and_then(LiveState::message)
    }

    /// Whether the host holds content back because the vault is locked.
    pub fn locked(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.rows.locked())
    }

    /// The host's words about the running turn changed (`None`: no turn runs). Only a change redraws.
    pub fn set_live_turn(&mut self, turn: Option<LiveTurn>, cx: &mut Context<Self>) {
        if let Some(label) = turn.as_ref().map(|turn| &turn.label).filter(|label| !label.is_empty()) {
            self.words.clone_from(label);
        }
        if self.turn.is_some() != turn.is_some() {
            self.turns += 1;
        }
        if self.turn != turn {
            self.turn = turn;
            cx.notify();
        }
    }

    /// How often a turn has started or ended here: what was read of the files before is older than the last.
    pub fn turn_changes(&self) -> u64 {
        self.turns
    }

    /// Whether a turn runs, as far as the host has words for it.
    pub fn turn_runs(&self) -> bool {
        self.turn.is_some()
    }

    /// The host's words where the first row of the turn will come: a message is sent and nothing answers it yet, as
    /// the host marks it on the rows. Rows that came since the mark was read take it away again.
    pub fn gap_words(&self) -> Option<&str> {
        let rows = self.rows()?.rows();
        let asked = rows.iter().rposition(|row| row.unanswered)?;
        let waits = |row: &TranscriptRowRecord| row.preamble || row.r#type == "user" || !row.current_turn;
        (!self.words.is_empty() && rows.iter().skip(asked + 1).all(waits)).then_some(self.words.as_str())
    }

    /// The running turn's thinking tokens, for the title of the thought that ends the transcript.
    pub fn thinking_tokens(&self) -> Option<String> {
        let thought = self.rows()?.rows().last().is_some_and(|row| row.r#type == "reasoning");
        self.turn.as_ref().filter(|turn| thought && !turn.tokens.is_empty()).map(|turn| turn.tokens.clone())
    }

    /// The fade of the row `key` now, if it arrived live a moment ago. `reduced_motion` is the system's setting.
    pub fn row_fade(&self, key: &str, reduced_motion: bool) -> Option<Fade> {
        self.enter.fade(key, now_ms(), reduced_motion)
    }
}

/// Milliseconds on a monotonic clock since the first call; only differences of it are used, so a change of the wall
/// clock cannot stretch or cut a fade.
pub(crate) fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    u64::try_from(START.get_or_init(std::time::Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "gap_words_tests.rs"]
mod gap_words_tests;
