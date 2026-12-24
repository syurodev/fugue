//! The avatar pill of the composer's quiet row: the lead's mark, the first runs' (FUG-555, FUG-590) or team members'
//! (FUG-591) avatars, a count of the rest as one more circle and, while one of them is at work, a mark of activity
//! (FUG-594). A card grows out of it, so its layout is fixed and `avatar_centre` can say where each shared avatar
//! stands.

use gpui::prelude::*;
use gpui::{div, point, AnyElement, App, Bounds, Div, FontWeight, Hsla, Pixels, Point, SharedString};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::px;
use ui_kit::{activity_dots, lucide, Tokens, ACTIVITY_W, COMPOSER_CHIP_H, ICON_SM, TEXT_CAPTION, TEXT_COUNT};

/// A pill is a chip of the row, so it is as high as one.
pub(crate) const PILL_H: f32 = COMPOSER_CHIP_H;
pub(crate) const PILL_AVATAR: f32 = 22.0;
/// How many runs or members the pill shows beside the lead, where there is room.
pub(crate) const PILL_RUNS: usize = 3;
const AVATAR_OVERLAP: f32 = 6.0;
const PILL_PAD: f32 = 4.0;
/// The ring that parts an avatar from the one under it.
const RING: f32 = 1.0;
const DOT_SIZE: f32 = 7.0;
/// From an avatar's far edge to its status dot's near edge: the dot and the avatar's ring.
pub(crate) const DOT_INSET: f32 = DOT_SIZE + RING;
/// Before the mark of activity, and after it.
const MARK_GAP: f32 = 4.0;
const MARK_END: f32 = 6.0;
/// The largest count the circle says.
const COUNT_CAP: usize = 99;

/// Who an avatar stands for.
#[derive(Clone)]
pub(crate) enum Face {
    /// A session, by its vendor's letter: the one that leads, or a team member.
    Mark(Option<&'static str>, Option<Status>),
    /// A run, by the host's initial and tint. An empty initial draws the generic mark.
    Run { initial: SharedString, tint: i32, status: Option<Status> },
    /// The agents the pill has no avatar for. It is the pill's own and never flies.
    More(usize),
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

/// The colour around the avatars of a pill and their dots, which is that of what they stand on.
#[derive(Clone)]
pub(crate) struct Ring {
    pub(crate) rest: Option<Hsla>,
    /// While the pointer is over this group, the chip under them is filled with another colour.
    pub(crate) hover: Option<(SharedString, Hsla)>,
}

impl Ring {
    pub(crate) fn flat(rest: Hsla) -> Self {
        Self { rest: Some(rest), hover: None }
    }

    /// No ring: the avatar lies on no other.
    pub(crate) fn none() -> Self {
        Self { rest: None, hover: None }
    }

    fn follow<E: InteractiveElement>(&self, el: E, filled: bool) -> E {
        match self.hover.clone() {
            Some((group, color)) => {
                el.group_hover(group, move |s| if filled { s.border_color(color).bg(color) } else { s.border_color(color) })
            }
            None => el,
        }
    }
}

/// The status dot of an avatar, to be placed by the caller; `None` when there is none to show.
pub(crate) fn status_mark(face: &Face, opacity: f32, ring: &Ring, cx: &App) -> Option<Div> {
    let t = Tokens::of(cx);
    let status = match face {
        Face::Mark(_, status) | Face::Run { status, .. } => (*status)?,
        Face::More(_) => return None,
    };
    let color = match status {
        Status::Active => t.status_info,
        Status::Danger => t.status_danger,
    };
    let dot = ring.follow(
        div().absolute().size(px(DOT_SIZE)).rounded_full().border_1().bg(color).when_some(ring.rest, |el, rest| el.border_color(rest)),
        false,
    );
    (opacity > 0.0).then(|| dot.opacity(opacity))
}

fn avatar_tone(tint: i32, t: &Tokens) -> (Hsla, Hsla) {
    match tint.rem_euclid(4) {
        0 => (t.tone_info.bg, t.tone_info.fg),
        1 => (t.tone_success.bg, t.tone_success.fg),
        2 => (t.tone_warning.bg, t.tone_warning.fg),
        _ => (t.tone_neutral.bg, t.tone_neutral.fg),
    }
}

fn count_label(more: usize) -> SharedString {
    format!("+{}", more.min(COUNT_CAP)).into()
}

/// An avatar `diameter` across. `dot` is the opacity of the run's status dot, 0 for none. `ring` is the colour of what
/// the avatar stands on, which parts it from the one under it; none where it lies on no other.
pub(crate) fn avatar(face: &Face, diameter: Pixels, dot: f32, ring: &Ring, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let (bg, fg, letter) = match face {
        Face::Mark(letter, _) => (t.fill_soft, t.fg, letter.map(SharedString::from)),
        Face::Run { initial, tint, .. } => {
            let (bg, fg) = avatar_tone(*tint, t);
            (bg, fg, (!initial.is_empty()).then(|| initial.clone()))
        }
        Face::More(more) => (t.fill_soft, t.fg_muted, Some(count_label(*more))),
    };
    let text = if matches!(face, Face::More(_)) { TEXT_COUNT } else { TEXT_CAPTION };
    let glyph: AnyElement = match letter {
        Some(letter) => div().text_size(px(text)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(letter).into_any_element(),
        None => lucide(Lucide::Bot, ICON_SM, cx).into_any_element(),
    };
    let outer = div()
        .relative()
        .flex_shrink_0()
        .size(diameter)
        .rounded_full()
        .border_1()
        .when_some(ring.rest, |el, rest| el.border_color(rest).bg(rest));
    ring.follow(outer, true)
        .child(div().size_full().rounded_full().bg(bg).flex().items_center().justify_center().child(glyph))
        .children(status_mark(face, dot, ring, cx).map(|mark| mark.right_0().bottom_0()))
}

/// The pill's content, without its surface: `faces`, then a circle for the `more` agents it has no room or avatar for.
/// With `avatars` off the faces keep their room but are not drawn, which leaves the parts that fade while the card
/// opens.
pub(crate) fn pill_content(faces: &[Face], more: usize, avatars: bool, activity: Activity, ring: &Ring, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let overlapped = |ix: usize, el: Div| el.when(ix > 0, |el| el.ml(px(-AVATAR_OVERLAP)));
    let circles = faces
        .iter()
        .enumerate()
        .map(|(ix, face)| overlapped(ix, avatar(face, px(PILL_AVATAR), 0.0, ring, cx)).when(!avatars, |el| el.opacity(0.0)));
    let rest = (more > 0).then(|| overlapped(faces.len(), avatar(&Face::More(more), px(PILL_AVATAR), 0.0, ring, cx)));
    // Over all the avatars, not on each: the next one would cover the dot.
    let top = (PILL_H - PILL_AVATAR) / 2.0 + PILL_AVATAR - DOT_INSET;
    let dots = faces.iter().enumerate().filter(|_| avatars).filter_map(|(ix, face)| {
        let left = PILL_PAD + ix as f32 * (PILL_AVATAR - AVATAR_OVERLAP) + PILL_AVATAR - DOT_INSET;
        status_mark(face, 1.0, ring, cx).map(|mark| mark.left(px(left)).top(px(top)))
    });
    let mark = (activity != Activity::Idle).then(|| {
        let dots = activity_dots("pill-activity", t.status_info, activity == Activity::Moving);
        div().flex_shrink_0().pl(px(MARK_GAP)).pr(px(MARK_END - PILL_PAD)).child(dots)
    });
    div().relative().flex().items_center().h_full().px(px(PILL_PAD)).children(circles).children(rest).children(dots).children(mark)
}

/// How wide the pill of `agents` is when it shows at most `runs` of them, with or without the mark of activity.
pub(crate) fn pill_width(agents: usize, runs: usize, mark: bool) -> f32 {
    let circles = 1 + agents.min(runs) + usize::from(agents > runs);
    let stack = PILL_AVATAR + (circles - 1) as f32 * (PILL_AVATAR - AVATAR_OVERLAP);
    stack + PILL_PAD + if mark { MARK_GAP + ACTIVITY_W + MARK_END } else { PILL_PAD }
}

/// Where the centre of the pill's avatar `index` is, in the window, for a pill drawn at `pill`.
pub(crate) fn avatar_centre(pill: Bounds<Pixels>, index: usize) -> Point<Pixels> {
    let x = PILL_PAD + PILL_AVATAR / 2.0 + index as f32 * (PILL_AVATAR - AVATAR_OVERLAP);
    point(pill.origin.x + px(x), pill.center().y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_is_capped() {
        assert_eq!(count_label(4), "+4");
        assert_eq!(count_label(99), "+99");
        assert_eq!(count_label(100), "+99");
    }
}
