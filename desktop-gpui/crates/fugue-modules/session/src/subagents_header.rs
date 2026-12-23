//! The avatar pill in the composer header: the lead's mark, the first runs' (FUG-555, FUG-590) or team members'
//! (FUG-591) avatars, an overflow label and a chevron. A card grows out of it, so its layout is fixed and
//! `avatar_centre` can say where each shared avatar stands.

use gpui::prelude::*;
use gpui::{div, point, AnyElement, App, Bounds, Div, FontWeight, Pixels, Point, SharedString};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::px;
use ui_kit::{lucide, Tokens, ICON_SM, TEXT_CAPTION};

pub(crate) const PILL_H: f32 = 32.0;
pub(crate) const PILL_AVATAR: f32 = 22.0;
/// How many runs or members the pill shows beside the lead.
pub(crate) const PILL_RUNS: usize = 3;
const AVATAR_OVERLAP: f32 = 6.0;
const PILL_PAD: f32 = 5.0;
const BORDER: f32 = 1.0;
const DOT_SIZE: f32 = 7.0;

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
    let (bg, fg, letter, status) = match face {
        Face::Mark(letter, status) => (t.fill_soft, t.fg, letter.map(SharedString::from), *status),
        Face::Run { initial, tint, status } => {
            let (bg, fg) = avatar_tone(*tint, t);
            (bg, fg, (!initial.is_empty()).then(|| initial.clone()), *status)
        }
    };
    let glyph: AnyElement = match letter {
        Some(letter) => div().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(letter).into_any_element(),
        None => lucide(Lucide::Bot, ICON_SM, cx).into_any_element(),
    };
    let dot_color = status.filter(|_| dot > 0.0).map(|status| match status {
        Status::Active => t.status_info,
        Status::Danger => t.status_danger,
    });
    div()
        .relative()
        .flex_shrink_0()
        .size(diameter)
        .rounded_full()
        .border_1()
        .border_color(t.surface_base)
        .bg(t.surface_base)
        .child(div().size_full().rounded_full().bg(bg).flex().items_center().justify_center().child(glyph))
        .when_some(dot_color, |el, color| {
            let at = div().absolute().right_0().bottom_0().size(px(DOT_SIZE)).rounded_full().border_1();
            el.child(at.border_color(t.surface_base).bg(color).opacity(dot))
        })
}

/// The pill's content, without its surface. With `avatars` off they keep their room but are not drawn, which leaves
/// the parts that fade while the card opens.
pub(crate) fn pill_content(faces: &[Face], overflow: Option<SharedString>, avatars: bool, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let circles = faces.iter().enumerate().map(|(ix, face)| {
        avatar(face, px(PILL_AVATAR), 1.0, cx).when(ix > 0, |el| el.ml(px(-AVATAR_OVERLAP))).when(!avatars, |el| el.opacity(0.0))
    });
    let more = overflow.map(|label| {
        div().flex_shrink_0().pl_1().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(t.fg_muted).child(label)
    });
    div()
        .flex()
        .items_center()
        .h_full()
        .pl(px(PILL_PAD))
        .pr_2()
        .children(circles)
        .children(more)
        .child(div().flex_shrink_0().pl_1().child(lucide(Lucide::ChevronDown, ICON_SM, cx)))
}

/// Where the centre of the pill's avatar `index` is, in the window, for a pill drawn at `pill`.
pub(crate) fn avatar_centre(pill: Bounds<Pixels>, index: usize) -> Point<Pixels> {
    let x = BORDER + PILL_PAD + PILL_AVATAR / 2.0 + index as f32 * (PILL_AVATAR - AVATAR_OVERLAP);
    point(pill.origin.x + px(x), pill.center().y)
}
