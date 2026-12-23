//! The avatar pill in the composer header: the lead's mark, the first runs' (FUG-555, FUG-590) or team members'
//! (FUG-591) avatars, an overflow label and, while one of them is at work, a mark of activity (FUG-594). A card grows out of it, so its layout is fixed and
//! `avatar_centre` can say where each shared avatar stands.

use gpui::prelude::*;
use gpui::{div, point, AnyElement, App, Bounds, Div, FontWeight, Pixels, Point, SharedString};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::px;
use ui_kit::{activity_dots, lucide, Tokens, ICON_SM, TEXT_CAPTION};

pub(crate) const PILL_H: f32 = 32.0;
pub(crate) const PILL_AVATAR: f32 = 22.0;
/// How many runs or members the pill shows beside the lead.
pub(crate) const PILL_RUNS: usize = 3;
const AVATAR_OVERLAP: f32 = 6.0;
const PILL_PAD: f32 = 5.0;
const BORDER: f32 = 1.0;
const DOT_SIZE: f32 = 7.0;
/// From an avatar's far edge to its status dot's near edge: the dot and the avatar's ring.
pub(crate) const DOT_INSET: f32 = DOT_SIZE + BORDER;

/// Who an avatar stands for.
#[derive(Clone)]
pub(crate) enum Face {
    /// A session, by its vendor's letter: the one that leads, or a team member.
    Mark(Option<&'static str>, Option<Status>),
    /// A run, by the host's initial and tint. An empty initial draws the generic mark.
    Run { initial: SharedString, tint: i32, status: Option<Status> },
}

#[derive(Clone, Copy)]
pub(crate) enum Status {
    Active,
    Danger,
}

/// The mark after the avatars.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Activity {
    /// Nothing is at work: no mark.
    Idle,
    /// The dots stand still, where they are not the thing seen.
    Still,
    Moving,
}

impl Activity {
    pub(crate) fn moving(busy: bool) -> Self {
        if busy {
            Self::Moving
        } else {
            Self::Idle
        }
    }

    pub(crate) fn at_rest(busy: bool) -> Self {
        if busy {
            Self::Still
        } else {
            Self::Idle
        }
    }
}

/// The status dot of an avatar, to be placed by the caller; `None` when there is none to show.
pub(crate) fn status_mark(face: &Face, opacity: f32, cx: &App) -> Option<Div> {
    let t = Tokens::of(cx);
    let status = match face {
        Face::Mark(_, status) | Face::Run { status, .. } => (*status)?,
    };
    let color = match status {
        Status::Active => t.status_info,
        Status::Danger => t.status_danger,
    };
    let dot = div().absolute().size(px(DOT_SIZE)).rounded_full().border_1().border_color(t.surface_base).bg(color);
    (opacity > 0.0).then(|| dot.opacity(opacity))
}

fn avatar_tone(tint: i32, t: &Tokens) -> (gpui::Hsla, gpui::Hsla) {
    match tint.rem_euclid(4) {
        0 => (t.tone_info.bg, t.tone_info.fg),
        1 => (t.tone_success.bg, t.tone_success.fg),
        2 => (t.tone_warning.bg, t.tone_warning.fg),
        _ => (t.tone_neutral.bg, t.tone_neutral.fg),
    }
}

/// An avatar `diameter` across. `dot` is the opacity of the run's status dot, 0 for none.
pub(crate) fn avatar(face: &Face, diameter: Pixels, dot: f32, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let (bg, fg, letter) = match face {
        Face::Mark(letter, _) => (t.fill_soft, t.fg, letter.map(SharedString::from)),
        Face::Run { initial, tint, .. } => {
            let (bg, fg) = avatar_tone(*tint, t);
            (bg, fg, (!initial.is_empty()).then(|| initial.clone()))
        }
    };
    let glyph: AnyElement = match letter {
        Some(letter) => div().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(letter).into_any_element(),
        None => lucide(Lucide::Bot, ICON_SM, cx).into_any_element(),
    };
    div()
        .relative()
        .flex_shrink_0()
        .size(diameter)
        .rounded_full()
        .border_1()
        .border_color(t.surface_base)
        .bg(t.surface_base)
        .child(div().size_full().rounded_full().bg(bg).flex().items_center().justify_center().child(glyph))
        .children(status_mark(face, dot, cx).map(|mark| mark.right_0().bottom_0()))
}

/// The pill's content, without its surface. With `avatars` off they keep their room but are not drawn, which leaves
/// the parts that fade while the card opens.
pub(crate) fn pill_content(faces: &[Face], overflow: Option<SharedString>, avatars: bool, activity: Activity, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let circles = faces.iter().enumerate().map(|(ix, face)| {
        avatar(face, px(PILL_AVATAR), 0.0, cx).when(ix > 0, |el| el.ml(px(-AVATAR_OVERLAP))).when(!avatars, |el| el.opacity(0.0))
    });
    // Over all the avatars, not on each: the next one would cover the dot.
    let top = (PILL_H - 2.0 * BORDER - PILL_AVATAR) / 2.0 + PILL_AVATAR - DOT_INSET;
    let dots = faces.iter().enumerate().filter(|_| avatars).filter_map(|(ix, face)| {
        let left = PILL_PAD + ix as f32 * (PILL_AVATAR - AVATAR_OVERLAP) + PILL_AVATAR - DOT_INSET;
        status_mark(face, 1.0, cx).map(|mark| mark.left(px(left)).top(px(top)))
    });
    let bare = overflow.is_none() && activity == Activity::Idle;
    let more = overflow.map(|label| {
        div().flex_shrink_0().pl_1().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(t.fg_muted).child(label)
    });
    let mark = (activity != Activity::Idle)
        .then(|| div().flex_shrink_0().pl_1().child(activity_dots("pill-activity", t.status_info, activity == Activity::Moving)));
    div()
        .relative()
        .flex()
        .items_center()
        .h_full()
        .pl(px(PILL_PAD))
        .map(|el| if bare { el.pr(px(PILL_PAD)) } else { el.pr_2() })
        .children(circles)
        .children(dots)
        .children(more)
        .children(mark)
}

/// Where the centre of the pill's avatar `index` is, in the window, for a pill drawn at `pill`.
pub(crate) fn avatar_centre(pill: Bounds<Pixels>, index: usize) -> Point<Pixels> {
    let x = BORDER + PILL_PAD + PILL_AVATAR / 2.0 + index as f32 * (PILL_AVATAR - AVATAR_OVERLAP);
    point(pill.origin.x + px(x), pill.center().y)
}
