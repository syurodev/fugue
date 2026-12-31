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
    /// How far the view has been moved to keep what is looked at, in all (`code_layer`).
    pub shifted: Rc<Cell<f32>>,
    pub rest: Rc<Cell<Rest>>,
    /// The buffer line gone to and its row now, which `code_layer` keeps right.
    pub goal: Rc<Cell<(u32, u32)>>,
}

/// Where the editor puts the view when `y` is asked: held short at the end of the file, by the heights of its
/// last layout.
fn held_to(state: &EditorState, y: Pixels) -> Pixels {
    if state.line_height().is_none() {
        return y;
    }
    let room = state.input_bounds().size.height.as_f32() - state.content_height_f64() as f32;
    gpui::px(y.as_f32().clamp(room.min(0.0), 0.0))
}

/// One move to a line.
pub(crate) struct Glide {
    state: WeakEntity<EditorState>,
    row: Pixels,
    goal: Rc<Cell<(u32, u32)>>,
    from: Pixels,
    started: Instant,
    band: LineDecorationCollection,
    strength: Rc<Cell<f32>>,
    newest: Rc<Cell<u64>>,
    number: u64,
    /// Where the view goes for what this move last asked, and where it then said it was. It takes it at its next
    /// layout, so it may be at either; anywhere else means the person has scrolled, and the move ends there.
    put: Option<(Pixels, Pixels)>,
    held: bool,
    shifted: Rc<Cell<f32>>,
    /// What of it this move has taken in.
    taken: f32,
    rest: Rc<Cell<Rest>>,
}

impl Glide {
    pub(crate) fn new(
        state: WeakEntity<EditorState>,
        row: Pixels,
        band: LineDecorationCollection,
        strength: Rc<Cell<f32>>,
        jump: Jump,
    ) -> Self {
        let (from, started, put, held) = (gpui::px(0.0), Instant::now(), None, false);
        let Jump { newest, number, shifted, rest, goal } = jump;
        let taken = shifted.get();
        Self { state, row, goal, from, started, band, strength, newest, number, put, held, shifted, taken, rest }
    }

    fn end(&self) -> Pixels {
        -(self.row * self.goal.get().1 as f32)
    }

    /// Takes in what the view was moved by since the last step, for a block above it that grew or shrank: where it
    /// was and where it is from move with it, and it is no scroll by the person. Where it goes is read from the row of
    /// its line, which counts every block above that line.
    fn follow(&mut self) {
        let by = self.shifted.get() - self.taken;
        if by != 0.0 {
            self.taken += by;
            let by = gpui::px(by);
            self.from += by;
            self.put = self.put.map(|(asked, read)| (asked + by, read + by));
        }
    }

    pub(crate) fn start(mut self, window: &mut Window, cx: &mut App) {
        let Some(state) = self.state.upgrade() else { return };
        let (to, far) = (self.end(), self.row * GLIDE_LINES);
        self.from = state.read(cx).scroll_offset().y.clamp(to - far, to + far);
        self.started = cx.background_executor().now();
        // An editor not yet laid out is still to be put on its line by the view.
        let now = state.read(cx).scroll_offset().y;
        self.put = state.read(cx).line_height().map(|_| (now, now));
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
        self.follow();
        let now = state.read(cx).scroll_offset().y;
        let off = |at: Pixels| (now - at).abs() > gpui::px(1.0);
        // Short of the line at the end of the file is where the view holds what was asked, so any other place is
        // the person's, however small the scroll: the move and the place it remembers are both given up.
        if self.put.is_some_and(|(asked, read)| off(asked) && off(read)) {
            self.held = true;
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
        let state = state.read(cx);
        self.put = Some((if held { now } else { held_to(state, y) }, state.scroll_offset().y));
        if share < 1.0 {
            window.on_next_frame(move |window, cx| self.step(window, cx));
        } else {
            self.wait(window, cx);
        }
    }

    /// The band stands for a moment, asking for nothing, then goes.
    fn wait(mut self, window: &mut Window, cx: &mut App) {
        // Worked out and not read back: the editor takes what was asked at its next layout, which may
        // come after the next frame's callbacks.
        if self.rest.get() == Rest::Gliding {
            let end = self.end();
            self.rest.set(Rest::At(self.state.upgrade().map_or(end, |state| held_to(state.read(cx), end))));
        }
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
