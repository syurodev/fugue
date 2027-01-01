//! A block whose height changes slides to the new one instead of jumping: a row that arrives, a detail that a press
//! opens or closes (`unfold.rs`), a tool line or a code block that comes in. What is below is pushed or pulled along,
//! and what is new comes into sight from the top down. Blocks sit inside blocks: the innermost one that changes slides,
//! and those around it follow it as it goes. Owner: the Kit layer. Callers: `fugue-module-session`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, App, Div, ElementId, Global, Pixels, Size, Window};

use crate::motion::motion_off;
use crate::spring::Spring;
use crate::timing::{GROW_AFTER, GROW_SPRING};

/// How long after a key pressed a row what changes counts as that press's doing.
const KEYED: Duration = Duration::from_millis(300);

/// When the keyboard last pressed something that `pressable` made.
struct Keyed(Instant);

impl Global for Keyed {}

/// The keyboard pressed something: what it opens or closes is taken at once, as the keyboard stays instant.
pub(crate) fn keyboard_pressed(cx: &mut App) {
    let now = cx.background_executor().now();
    cx.set_global(Keyed(now));
}

/// Whether heights are taken at once now. Not the window's last input: the Enter that sent a message must not stop the
/// reply from sliding.
pub(crate) fn instant(window: &Window, cx: &App) -> bool {
    let now = cx.background_executor().now();
    motion_off(window, cx) || cx.try_global::<Keyed>().is_some_and(|keyed| now.saturating_duration_since(keyed.0) < KEYED)
}

/// How many heights have been drawn on their way. A block compares it before and after what is in it is drawn.
#[derive(Default)]
struct Moves(u64);

impl Global for Moves {}

fn moves(cx: &App) -> u64 {
    cx.try_global::<Moves>().map_or(0, |moves| moves.0)
}

/// How much height blocks have given up since the app started, counted as each is drawn.
#[derive(Default)]
struct Given(f64);

impl Global for Given {}

/// A list that holds room for what is under a row learns each row's height after it is drawn. What this grew by since
/// the frame began is how much shorter the rows drawn so far may be than they were known to be.
pub fn given_up(cx: &App) -> f64 {
    cx.try_global::<Given>().map_or(0.0, |given| given.0)
}

/// Drawn after what is in a block: says whether any of it is on its way.
#[derive(IntoElement)]
struct Watch {
    since: u64,
    inside: Rc<Cell<bool>>,
}

impl RenderOnce for Watch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.inside.set(moves(cx) != self.since);
        div().absolute()
    }
}

/// What is held of one block from one draw to the next.
pub(crate) struct Height {
    /// The size of the content as last laid out.
    measured: Rc<Cell<Option<Size<Pixels>>>>,
    /// Whether something in the content was on its way when it was last drawn.
    inside: Rc<Cell<bool>>,
    shown: Spring,
    born: Instant,
    width: Option<Pixels>,
    /// The last draw let the content take its own height.
    taken: bool,
    /// It grows from nothing, and slides from its first change on.
    arriving: bool,
}

/// How a block is drawn now.
#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    /// `None` leaves the block at its own height.
    pub(crate) height: Option<Pixels>,
    pub(crate) moving: bool,
    /// How much shorter it is than when it was drawn last.
    gave: f32,
}

impl Drawn {
    /// Counts what the block gave up. A pixel more covers what heights are rounded by.
    pub(crate) fn count(self, cx: &mut App) {
        if self.gave > 0.0 {
            cx.default_global::<Given>().0 += f64::from(self.gave + 1.0);
        }
    }
}

impl Height {
    pub(crate) fn new(now: Instant, arriving: bool) -> Self {
        Self { measured: Rc::default(), inside: Rc::default(), shown: Spring::new(), born: now, width: None, taken: false, arriving }
    }

    /// The height of the content as last laid out, or `None` before it has been.
    pub(crate) fn natural(&self) -> Option<Pixels> {
        self.measured.get().map(|size| size.height)
    }

    /// The height to draw the block at. A block that is `shut` goes to nothing.
    pub(crate) fn step(&mut self, shut: bool, at_once: bool, now: Instant, window: &mut Window) -> Drawn {
        let drawn = |height: f32, target: f32, was: f32| Drawn {
            height: Some(gpui::px(height)),
            moving: height != target,
            gave: (was - height).max(0.0),
        };
        let still = Drawn { height: None, moving: false, gave: 0.0 };
        let Some(size) = self.measured.get() else {
            if !self.arriving || at_once || shut {
                return still;
            }
            self.shown.set(0.0);
            return Drawn { height: Some(gpui::px(0.0)), moving: true, gave: 0.0 };
        };
        let natural = f32::from(size.height);
        // A new width wraps the text anew: the layout changed, not what is in the block.
        let resized = self.width.replace(size.width).is_some_and(|width| width != size.width);
        let old = self.arriving || now.saturating_duration_since(self.born) >= GROW_AFTER;
        // What was drawn at its own height is where the block is now, though that was not measured when it was drawn:
        // a slide from the height before would hide what has been seen and bring it in again.
        if std::mem::take(&mut self.taken) {
            self.shown.set(natural);
        }
        // What slides inside carries the block with it: a second slide around it would only trail behind. A block that
        // closes rolls up however new it is.
        if at_once || resized || (!shut && (!old || self.inside.get())) {
            if shut {
                let was = self.shown.at();
                self.shown.set(0.0);
                return drawn(0.0, 0.0, was);
            }
            self.taken = true;
            return still;
        }
        let target = if shut { 0.0 } else { natural };
        self.shown.start_at(natural);
        let was = self.shown.at();
        let height = self.shown.step(target, now, GROW_SPRING);
        if height != target {
            window.request_animation_frame();
        }
        drawn(height, target, was)
    }

    /// `content` in a box of the height that `step` gave, which is measured for the next one.
    pub(crate) fn block(&self, drawn: Drawn, content: AnyElement, cx: &mut App) -> Div {
        if drawn.moving {
            cx.default_global::<Moves>().0 += 1;
        }
        let measured = self.measured.clone();
        let measure = canvas(
            move |bounds, window, _| {
                if measured.replace(Some(bounds.size)) != Some(bounds.size) {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let watch = Watch { since: moves(cx), inside: self.inside.clone() };
        // The content keeps its own height inside, which is what is measured.
        let inner = div().relative().w_full().flex_shrink_0().child(content).child(measure).child(watch);
        let outer = div().w_full().flex().flex_col().child(inner);
        match drawn.height {
            // Clipped also at rest: what is in the block can change before this knows, and must not be painted over what
            // is under it for the one draw until the slide starts.
            Some(height) => outer.h(height).overflow_hidden(),
            None => outer,
        }
    }
}

/// A block at its height, which is slid to when it changes.
#[derive(IntoElement)]
pub struct Grow {
    id: ElementId,
    content: AnyElement,
    arriving: bool,
}

/// `content` under `id`, which names the same block from one draw to the next. A block drawn for the first time, and
/// for a moment after, takes its height at once: a list that draws a row again while it scrolls moves nothing.
pub fn grow(id: impl Into<ElementId>, content: impl IntoElement) -> Grow {
    Grow { id: id.into(), content: content.into_any_element(), arriving: false }
}

impl Grow {
    /// A block that has just arrived grows from nothing, so what it pushes aside slides.
    pub fn arriving(mut self, arriving: bool) -> Self {
        self.arriving = arriving;
        self
    }
}

impl RenderOnce for Grow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (now, arriving) = (cx.background_executor().now(), self.arriving);
        let held = window.use_keyed_state(self.id, cx, |_, _| Height::new(now, arriving));
        let at_once = instant(window, cx);
        held.update(cx, |held, cx| {
            let drawn = held.step(false, at_once, now, window);
            drawn.count(cx);
            held.block(drawn, self.content, cx)
        })
    }
}

#[cfg(test)]
#[path = "grow_tests.rs"]
mod tests;
