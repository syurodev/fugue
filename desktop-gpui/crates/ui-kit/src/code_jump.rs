//! A jump to a line of the code view (FUG-496): the view glides there, the lines are banded, and the band fades after a
//! moment. It asks for frames only while something changes.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{point, App, Hsla, Pixels, WeakEntity, Window};
use gpui_component::input::{EditorState, LineDecoration, LineDecorationCollection, LineDecorationProvider};

use crate::theme::Tokens;
use crate::timing::Follow;

/// A jump of more lines than this starts this far from its end, so the eye sees where it comes from without the
/// whole file flying past.
const GLIDE_LINES: f32 = 40.0;
/// How long the band stands once the view has arrived, and how long it takes to go.
pub(crate) const MARK_STAYS: Duration = Duration::from_millis(1600);
pub(crate) const MARK_GOES: Duration = Duration::from_millis(600);

/// The band behind the marked rows; `strength` is how much of it shows.
pub(crate) struct Mark {
    pub rows: Range<usize>,
    pub strength: Rc<Cell<f32>>,
}

impl LineDecorationProvider for Mark {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let fill: Hsla = Tokens::of(cx).tone_info.bg;
        let fill = fill.opacity(self.strength.get());
        let shown = self.rows.start.max(rows.start)..self.rows.end.min(rows.end);
        shown.map(|row| LineDecoration::new(row).with_background(fill)).collect()
    }
}

/// Where the newest jump has left the view, so that "has it been moved since" can be asked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Rest {
    /// No jump, or the person has scrolled.
    #[default]
    Moved,
    /// On its way there.
    Gliding,
    /// Where it came to stand.
    At(Pixels),
}

/// What says whether a jump is still the newest, and where it has left the view.
pub(crate) struct Jump {
    pub newest: Rc<Cell<u64>>,
    pub number: u64,
    pub rest: Rc<Cell<Rest>>,
}

/// One move to a line.
pub(crate) struct Glide {
    state: WeakEntity<EditorState>,
    row: Pixels,
    line: u32,
    from: Pixels,
    started: Instant,
    band: LineDecorationCollection,
    strength: Rc<Cell<f32>>,
    newest: Rc<Cell<u64>>,
    number: u64,
    /// Where this move last asked for and where the view then said it was: a place that is neither means the person
    /// has scrolled, and it lets go. The editor may take what was asked only at its next layout, or hold the view short
    /// of the end of the file.
    put: Option<(Pixels, Pixels)>,
    held: bool,
    rest: Rc<Cell<Rest>>,
}

impl Glide {
    pub(crate) fn new(
        state: WeakEntity<EditorState>,
        row: Pixels,
        line: u32,
        band: LineDecorationCollection,
        strength: Rc<Cell<f32>>,
        jump: Jump,
    ) -> Self {
        let (from, started, put, held) = (gpui::px(0.0), Instant::now(), None, false);
        let Jump { newest, number, rest } = jump;
        Self { state, row, line, from, started, band, strength, newest, number, put, held, rest }
    }

    fn end(&self) -> Pixels {
        -(self.row * self.line as f32)
    }

    pub(crate) fn start(mut self, window: &mut Window, cx: &mut App) {
        let Some(state) = self.state.upgrade() else { return };
        let (to, far) = (self.end(), self.row * GLIDE_LINES);
        self.from = state.read(cx).scroll_offset().y.clamp(to - far, to + far);
        self.started = cx.background_executor().now();
        if cx.reduce_motion() {
            self.strength.set(1.0);
            state.update(cx, |state, cx| {
                let x = state.scroll_offset().x;
                state.set_scroll_offset(point(x, to), cx);
            });
            return self.wait(window, cx);
        }
        self.strength.set(0.0);
        window.on_next_frame(move |window, cx| self.step(window, cx));
    }

    fn step(mut self, window: &mut Window, cx: &mut App) {
        let Some(state) = self.state.upgrade().filter(|_| self.newest.get() == self.number) else { return };
        // The editor's own rows, once it has drawn them.
        self.row = state.read(cx).line_height().unwrap_or(self.row);
        let at = cx.background_executor().now().saturating_duration_since(self.started);
        let share = (at.as_secs_f32() / Follow::RESIZE.length.as_secs_f32()).min(1.0);
        self.strength.set(share);
        let now = state.read(cx).scroll_offset().y;
        let off = |at: Pixels| (now - at).abs() > gpui::px(1.0);
        let strayed = self.put.filter(|&(asked, read)| off(asked) && off(read));
        self.held |= strayed.is_some();
        // Short of what was asked is the end of the file holding the view; anywhere else is the person.
        let between = |(asked, read): (Pixels, Pixels)| (now - asked).as_f32() * (now - read).as_f32() <= 0.0;
        if strayed.is_some_and(|put| !between(put)) {
            self.rest.set(Rest::Moved);
        }
        let y = self.from + (self.end() - self.from) * (Follow::RESIZE.ease)(share);
        let held = self.held;
        state.update(cx, |state, cx| {
            if !held {
                let x = state.scroll_offset().x;
                state.set_scroll_offset(point(x, y), cx);
            }
            cx.notify();
        });
        self.put = Some((if held { now } else { y }, state.read(cx).scroll_offset().y));
        if share < 1.0 {
            window.on_next_frame(move |window, cx| self.step(window, cx));
        } else {
            self.wait(window, cx);
        }
    }

    /// The band stands for a moment, asking for nothing, then goes.
    fn wait(mut self, window: &mut Window, cx: &mut App) {
        // A frame on, the editor has drawn what was asked, short of it at the end of a file.
        let (state, rest, newest, number) = (self.state.clone(), self.rest.clone(), self.newest.clone(), self.number);
        window.on_next_frame(move |_, cx| {
            let Some(state) = state.upgrade().filter(|_| newest.get() == number && rest.get() == Rest::Gliding) else { return };
            rest.set(Rest::At(state.read(cx).scroll_offset().y));
        });
        let timer = cx.background_executor().timer(MARK_STAYS);
        window
            .spawn(cx, async move |cx| {
                timer.await;
                cx.update(|window, cx| {
                    self.started = cx.background_executor().now();
                    self.fade(window, cx);
                })
                .ok();
            })
            .detach();
    }

    fn fade(self, window: &mut Window, cx: &mut App) {
        let Some(state) = self.state.upgrade().filter(|_| self.newest.get() == self.number) else { return };
        let at = cx.background_executor().now().saturating_duration_since(self.started);
        let share = if cx.reduce_motion() { 1.0 } else { (at.as_secs_f32() / MARK_GOES.as_secs_f32()).min(1.0) };
        self.strength.set(1.0 - share);
        state.update(cx, |_, cx| cx.notify());
        if share < 1.0 {
            window.on_next_frame(move |window, cx| self.fade(window, cx));
        } else {
            self.band.clear(cx);
        }
    }
}
