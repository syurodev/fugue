//! How long Fugue's own motion takes, by what it is for (FUG-632). A module picks a role and has no way to build
//! another, so every duration is read and tuned here. Not here: the Kit's `theme().motion_tokens()`, which its
//! components and `fade_time` use; the fade of a row that arrives, a rule of `fugue-store`; and the loop of the
//! activity dots, which is no transition.

use std::time::Duration;

use crate::morph::{ease_in_out, ease_out};

/// How long a surface that only fades under reduced motion takes to do it.
pub(crate) const REDUCED_FADE: Duration = Duration::from_millis(120);

/// How long words that took the place of others take to come in: as long as the Kit's fade of a streamed word.
pub(crate) const WORDS_ARRIVE: Duration = Duration::from_millis(280);

/// How old a block is before a change of its height is slid (`grow.rs`). Younger than this, it is still being laid
/// out for the first time, as a row that a scroll brings back is.
pub(crate) const GROW_AFTER: Duration = Duration::from_millis(300);

/// How stiff the spring of a block's height is (`grow.rs`): it is all but there after a quarter of a second.
pub(crate) const GROW_SPRING: f32 = 28.0;

/// The two durations of something that a `Morph` opens and closes.
#[derive(Clone, Copy)]
pub struct Opening {
    pub(crate) open: Duration,
    pub(crate) close: Duration,
}

impl Opening {
    /// The card that grows out of a pill or a sidebar row.
    pub(crate) const CARD: Self = Self::ms(460, 380);
    /// A panel or menu that grows out of its chip, or out of the point it was asked for at.
    pub const SURFACE: Self = Self::ms(300, 220);
    /// A line, chip or tab that folds in and out.
    pub const FOLD: Self = Self::ms(240, 200);
    /// A block of the page that folds in or away (an approval card, the stopped banner): the Kit's normal duration.
    pub const NOTICE: Self = Self::ms(180, 180);
    /// The menu at the caret: it appears while typing, so it is quick.
    pub const CARET_MENU: Self = Self::ms(160, 120);
    /// The light on a place that files are dragged over.
    pub const DROP_HIGHLIGHT: Self = Self::ms(160, 120);
    /// A slot on its way to another place in the grid (`travel.rs`). It only ever goes forward.
    pub(crate) const FRAME: Self = Self::ms(280, 280);
    /// The box of a new session on its way to its docked place. It only ever goes that way.
    pub const GLIDE: Self = Self::ms(420, 420);

    const fn ms(open: u64, close: u64) -> Self {
        Self { open: Duration::from_millis(open), close: Duration::from_millis(close) }
    }
}

/// The times of a slot that changes module (`module_switch.rs`).
#[derive(Clone, Copy)]
pub(crate) struct ModuleSwitch {
    /// How long what leaves takes to fade.
    pub(crate) leave: Duration,
    /// How long what arrives waits after the press, and how long it then takes to fade in and arrive.
    pub(crate) wait: Duration,
    pub(crate) arrive: Duration,
}

impl ModuleSwitch {
    pub(crate) const ROLE: Self =
        Self { leave: Duration::from_millis(90), wait: Duration::from_millis(60), arrive: Duration::from_millis(180) };
}

/// The duration and easing of a value that a `Tween` takes after its target.
#[derive(Clone, Copy)]
pub struct Follow {
    pub(crate) length: Duration,
    pub(crate) ease: fn(f32) -> f32,
}

impl Follow {
    /// What follows the user's own keystroke: it starts fast and lands gently.
    pub const KEYSTROKE: Self = Self { ease: ease_out, ..Self::ms(200) };
    /// A part that takes or gives room.
    pub const RESIZE: Self = Self::ms(220);
    /// The thumb of a slider on its way to a step.
    pub const THUMB: Self = Self::ms(160);
    /// One icon of a button giving way to another.
    pub const ICON_SWAP: Self = Self::ms(140);
    /// A small change of state (FUG-637): a chevron's turn, a status dot's colour, Copy and its tick.
    pub const STATE: Self = Self::ms(120);
    /// A badge that comes and goes.
    pub const BADGE: Self = Self::ms(180);

    const fn ms(length: u64) -> Self {
        Self { length: Duration::from_millis(length), ease: ease_in_out }
    }
}

/// How often at most a window that is not in front is drawn (GPUI's own is 30 a second): ten. What the agent is at
/// still shows there, at about half the processor time. Scrolling such a window is not held to it.
pub const FRAME_BEHIND: Duration = Duration::from_millis(100);
