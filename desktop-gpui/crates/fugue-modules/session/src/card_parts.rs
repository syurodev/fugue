//! What a card is made of (FUG-590, FUG-591): its measures and place in the window, the header, the rows with the
//! thin tree that joins them to the lead, and the footer. Everything a model or vendor wrote is drawn as plain
//! truncated text.

use gpui::prelude::*;
use gpui::{div, point, AnyElement, App, Bounds, Context, Div, ElementId, FontWeight, Pixels, Point, SharedString, Size};
use gpui_component::shimmer::ShimmerText;
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{
    icon_button, new_slot_button, panel_pressable, pill, pressable_apart, px, ramp, screen_px, ButtonKind, ControlSize, Tokens, ICON_SM,
    TEXT_CAPTION, TEXT_SM,
};

use crate::card_shell::{CardHost, CardShell};
use crate::subagents_header::{avatar, Face, Ring, PILL_H};

const CARD_W: f32 = 320.0;
/// The room the card keeps to the edges of the window.
const MARGIN: f32 = 8.0;
const PAD: f32 = 10.0;
const HEAD_H: f32 = 52.0;
const ROW_H: f32 = 40.0;
/// The rows in view before the list scrolls.
const VISIBLE_ROWS: usize = 6;
/// The footer with the Now bar, which covers the pill the card grew out of.
const FOOT_H: f32 = 44.0;
/// The room under the last row of a card without a footer: with the space inside a row, what the sides have.
const END_PAD: f32 = 8.0;
/// What a card without a footer leaves between itself and the anchor it stands over, so the anchor stays in view and
/// takes a second press. The card's top and rows stay put when a footer comes or goes.
const ANCHOR_GAP: f32 = FOOT_H - PILL_H - END_PAD;
const LEAD_AVATAR: f32 = 24.0;
const ROW_AVATAR: f32 = 20.0;
/// The x of the tree's trunk, under the lead, and of a row's avatar and text.
const TRUNK_X: f32 = PAD + LEAD_AVATAR / 2.0;
const AVATAR_X: f32 = TRUNK_X + 16.0;
const TEXT_X: f32 = AVATAR_X + ROW_AVATAR + 8.0;
const SLIDE: f32 = 10.0;
/// The most characters of a model's line that are laid out.
const MAX_LINE: usize = 160;

/// The first line of a text a model or vendor wrote, cut to a length worth laying out.
pub(crate) fn one_line(text: &str) -> SharedString {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(MAX_LINE) {
        Some((end, _)) => line[..end].to_owned().into(),
        None => line.to_owned().into(),
    }
}

/// Where the card's avatar `index` stands (the lead, then the rows) and how wide it is.
pub(crate) fn avatar_place(index: usize, card: Bounds<Pixels>, scrolled: Pixels) -> (Point<Pixels>, f32) {
    match index.checked_sub(1) {
        None => (card.origin + point(px(TRUNK_X), px(HEAD_H / 2.0)), LEAD_AVATAR),
        Some(row) => {
            let y = px(HEAD_H + ROW_H * row as f32 + ROW_H / 2.0) + scrolled;
            (card.origin + point(px(AVATAR_X + ROW_AVATAR / 2.0), y), ROW_AVATAR)
        }
    }
}

/// The card's place in the window, and the room under its rows.
#[derive(Clone, Copy)]
pub(crate) struct Layout {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) foot: f32,
}

impl Layout {
    /// Whether the card lies over `anchor`, which is then not seen and takes no press of its own.
    pub(crate) fn covers(&self, anchor: Bounds<Pixels>) -> bool {
        anchor.top() < self.bounds.bottom() && anchor.bottom() > self.bounds.top()
    }
}

fn height_of(rows: usize, foot: f32) -> Pixels {
    px(HEAD_H + ROW_H * rows.min(VISIBLE_ROWS) as f32 + foot)
}

fn placed(anchor: Bounds<Pixels>, y: Pixels, height: Pixels, viewport: Size<Pixels>, foot: f32) -> Layout {
    let margin = px(MARGIN);
    let width = px(CARD_W).min(viewport.width - margin * 2.0);
    let x = anchor.origin.x.min(viewport.width - margin - width).max(margin);
    Layout { bounds: Bounds::new(point(x, y.max(margin)), gpui::size(width, height)), foot }
}

/// The card of a pill. With a footer it stands on the pill's bottom left corner, the footer over the pill, and is no
/// taller than the room above. Without one it keeps off the pill: just over it, or, where not even the header and a
/// row fit there and the room below is larger, just under it. It is kept inside the window.
pub(crate) fn layout_above(rows: usize, footer: bool, anchor: Bounds<Pixels>, viewport: Size<Pixels>) -> Layout {
    let margin = px(MARGIN);
    if footer {
        let height = height_of(rows, FOOT_H).min(anchor.bottom() - margin).max(px(HEAD_H + ROW_H + FOOT_H));
        return placed(anchor, anchor.bottom() - height, height, viewport, FOOT_H);
    }
    let (bottom, top) = (anchor.top() - px(ANCHOR_GAP), anchor.bottom() + px(ANCHOR_GAP));
    let (above, below) = (bottom - margin, viewport.height - margin - top);
    let up = above >= px(HEAD_H + ROW_H + END_PAD) || above >= below;
    let height = height_of(rows, END_PAD).min(if up { above } else { below }).max(px(0.0));
    let y = if up { bottom - height } else { top };
    placed(anchor, y, height, viewport, END_PAD)
}

/// The card of a row: it hangs from the row's top where it fits, else stands just over the row, else takes the side
/// with more room.
pub(crate) fn layout_beside_row(rows: usize, anchor: Bounds<Pixels>, viewport: Size<Pixels>) -> Layout {
    let margin = px(MARGIN);
    let below = viewport.height - margin - anchor.top();
    // A row at the very bottom of the window reaches into the margin: the card stops short of it.
    let bottom = (anchor.top() - px(ANCHOR_GAP)).min(viewport.height - margin);
    let above = bottom - margin;
    let wanted = height_of(rows, END_PAD);
    let hang = wanted <= below || (wanted > above && below >= above);
    let room = if hang { below } else { above };
    let height = wanted.min(room).max(px(HEAD_H + ROW_H + END_PAD)).min(viewport.height - margin * 2.0);
    let y = if hang { anchor.top().min(viewport.height - margin - height) } else { bottom - height };
    placed(anchor, y, height, viewport, END_PAD)
}

/// The top of a card.
pub(crate) struct Head {
    pub(crate) title: SharedString,
    pub(crate) sub: SharedString,
    pub(crate) working: i64,
    pub(crate) lead: Option<Face>,
}

/// One row of a card.
pub(crate) struct Line {
    pub(crate) title: SharedString,
    pub(crate) detail: Option<SharedString>,
    pub(crate) danger: bool,
    pub(crate) shimmer: bool,
    pub(crate) face: Option<Face>,
    pub(crate) mark: Option<Div>,
    /// Whether the row can be opened in a slot of its own (FUG-712).
    pub(crate) apart: bool,
}

/// A card with its lines, header and footer, laid out at its final size.
pub(crate) struct Body<T> {
    pub(crate) head: Head,
    pub(crate) lines: Vec<Line>,
    pub(crate) footer: Option<AnyElement>,
    /// How many of the anchor's avatars fly to the card. 0 draws them all from the start.
    pub(crate) flying: usize,
    pub(crate) on_title: fn(&mut T, &mut Context<T>),
    /// The row, and whether the press asked for a slot of its own.
    pub(crate) on_row: fn(&mut T, usize, bool, &mut Context<T>),
}

/// The box of the state mark at the end of a row.
pub(crate) fn mark_slot() -> Div {
    div().flex_shrink_0().size(px(ICON_SM)).flex().items_center().justify_center()
}

/// The elbow that joins a row to the lead: down the trunk to the row's middle, then across to its avatar, and on
/// down when more rows follow.
fn elbow(last: bool, opacity: f32, cx: &App) -> Div {
    let line = Tokens::of(cx).fg_subtle;
    let corner = div()
        .absolute()
        .left(px(TRUNK_X))
        .top_0()
        .w(px(AVATAR_X - TRUNK_X - 2.0))
        .h(px(ROW_H / 2.0))
        .border_l_1()
        .border_b_1()
        .border_color(line)
        .rounded_bl(px(ui_kit::RADIUS_SM));
    let below = (!last).then(|| div().absolute().left(px(TRUNK_X)).top_0().h_full().w(screen_px(1.0)).bg(line));
    div().absolute().size_full().opacity(opacity * 0.4).child(corner).children(below)
}

pub(crate) fn body<T: CardHost>(shell: &CardShell, body: Body<T>, u: f32, layout: Layout, cx: &mut Context<T>) -> Div {
    let Layout { bounds, foot } = layout;
    let Body { head, lines, footer, flying, on_title, on_row } = body;
    let count = lines.len();
    let rows: Vec<_> = lines
        .into_iter()
        .enumerate()
        .map(|(ix, line)| row(shell, line, RowAt { ix, last: ix + 1 == count, u, flying }, on_row, cx))
        .collect();
    let t = Tokens::of(cx);
    let footer = footer.map(|footer| {
        div().absolute().bottom_0().left_0().w_full().h(px(foot)).px(px(PAD)).pt_1().opacity(ramp(u, 0.68, 1.0)).child(footer)
    });
    // The trunk from under the lead to the first row.
    let trunk = (count > 0).then(|| {
        div()
            .absolute()
            .left(px(TRUNK_X))
            .top(px((HEAD_H + LEAD_AVATAR) / 2.0))
            .h(px((HEAD_H - LEAD_AVATAR) / 2.0))
            .w(screen_px(1.0))
            .bg(t.fg_subtle)
            .opacity(ramp(u, 0.66, 0.96) * 0.4)
    });
    div()
        .relative()
        .size_full()
        .children(trunk)
        .child(header(head, u, flying, on_title, cx))
        .child(
            div()
                .id("card-rows")
                .absolute()
                .left_0()
                .top(px(HEAD_H))
                .w_full()
                .h((bounds.size.height - px(HEAD_H + foot)).max(px(0.0)))
                .overflow_y_scroll()
                .track_scroll(&shell.scroll)
                .children(rows),
        )
        .children(footer)
}

fn header<T: CardHost>(head: Head, u: f32, flying: usize, on_title: fn(&mut T, &mut Context<T>), cx: &mut Context<T>) -> Div {
    let t = Tokens::of(cx);
    let (fg, muted, tone) = (t.fg, t.fg_muted, t.tone_info);
    let shown = ramp(u, 0.6, 0.92);
    let working = (head.working > 0).then(|| pill(format!("{} at work", head.working), tone.bg, tone.fg, cx));
    let title = div()
        .id("card-title")
        .flex_1()
        .min_w_0()
        .px_1()
        .child(div().truncate().text_size(px(TEXT_SM)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(head.title))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(TEXT_CAPTION))
                .text_color(muted)
                .child(div().truncate().child(head.sub))
                .children(working.map(|badge| div().flex_shrink_0().child(badge))),
        );
    let this = cx.weak_entity();
    let title = panel_pressable(
        title,
        move |cx| {
            this.update(cx, on_title).ok();
        },
        cx,
    );
    let close = icon_button(
        "card-close",
        ButtonKind::Ghost,
        Lucide::X,
        "Close",
        ControlSize::Compact,
        cx,
        cx.listener(|this, _, window, cx| this.shell_mut().close(Some(window), cx)),
    );
    let lead = head.lead.filter(|_| u >= 1.0 || flying == 0).map(|face| avatar(&face, px(LEAD_AVATAR), 0.0, &Ring::none(), cx));
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(px(HEAD_H))
        .flex()
        .items_center()
        .child(div().absolute().left(px(PAD)).top(px((HEAD_H - LEAD_AVATAR) / 2.0)).children(lead))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .w_full()
                .pl(px(PAD + LEAD_AVATAR + 4.0))
                .pr(px(PAD))
                .opacity(shown)
                .child(title)
                .child(div().flex_shrink_0().child(close)),
        )
}

/// Where a row stands and how far the card has grown.
struct RowAt {
    ix: usize,
    last: bool,
    u: f32,
    flying: usize,
}

fn row<T: CardHost>(
    shell: &CardShell,
    line: Line,
    at: RowAt,
    on_row: fn(&mut T, usize, bool, &mut Context<T>),
    cx: &mut Context<T>,
) -> Div {
    let RowAt { ix, last, u, flying } = at;
    let start = 0.6 + 0.03 * ix.min(VISIBLE_ROWS - 1) as f32;
    let shown = ramp(u, start, start + 0.25);
    let slide = px(-SLIDE * (1.0 - shown));
    let t = Tokens::of(cx);
    let (fg, muted, danger) = (t.fg, t.fg_muted, t.status_danger);
    let name = line.title.clone();
    let title = div().truncate().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(fg).map(|el| {
        if line.shimmer {
            el.child(ShimmerText::new(line.title).id(("card-shimmer", ix)))
        } else {
            el.child(line.title)
        }
    });
    let detail = line
        .detail
        .map(|detail| div().truncate().text_size(px(TEXT_CAPTION)).text_color(if line.danger { danger } else { muted }).child(detail));
    // In flight, the avatars the pill shows are drawn above the card, not here.
    let circle = line.face.filter(|_| u >= 1.0 || ix + 1 >= flying).map(|face| avatar(&face, px(ROW_AVATAR), 0.0, &Ring::none(), cx));
    let group = SharedString::from(format!("card-row-{ix}"));
    let apart = line.apart.then(|| {
        let this = cx.weak_entity();
        let open = move |cx: &mut App| {
            this.update(cx, |this, cx| on_row(this, ix, true, cx)).ok();
        };
        new_slot_button(("card-new-slot", ix), (group.clone(), shell.lit == Some(ix)), &name, open, cx)
            .debug_selector(move || format!("card-new-slot-{ix}"))
    });
    let content = div()
        .id(ElementId::Integer(ix as u64))
        .group(group)
        .track_focus(&shell.rows[ix])
        .absolute()
        .top_0()
        .left(slide)
        .size_full()
        .flex()
        .items_center()
        .pl(px(TEXT_X))
        .pr(px(PAD))
        .gap_2()
        .child(div().absolute().left(px(AVATAR_X)).top(px((ROW_H - ROW_AVATAR) / 2.0 - 1.0)).children(circle))
        .child(div().flex_1().min_w_0().child(title).children(detail))
        .children(apart)
        .children(line.mark);
    let this = cx.weak_entity();
    let content = pressable_apart(
        content,
        Tokens::of(cx).panel_hover,
        move |apart, cx| {
            this.update(cx, |this, cx| on_row(this, ix, apart, cx)).ok();
        },
        cx,
    );
    div()
        .relative()
        .w_full()
        .h(px(ROW_H))
        .flex_shrink_0()
        .child(elbow(last, ramp(u, 0.66, 0.96), cx))
        .child(div().absolute().size_full().opacity(shown).child(content))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(screen_px(x), screen_px(y)), gpui::size(screen_px(236.0), screen_px(44.0)))
    }

    #[test]
    fn a_card_stays_inside_the_window_and_ends_right_after_its_last_row() {
        let viewport = gpui::size(screen_px(900.0), screen_px(600.0));
        for y in [0.0, 80.0, 300.0, 420.0, 556.0] {
            for rows in [1, 3, 8] {
                let row = rect(12.0, y);
                let layout = layout_beside_row(rows, row, viewport);
                let Layout { bounds, .. } = layout;
                assert!(bounds.top() >= screen_px(MARGIN) && bounds.bottom() <= viewport.height - screen_px(MARGIN), "{y}: {bounds:?}");
                assert!(bounds.size.height <= height_of(rows, END_PAD), "{y}: {bounds:?}");
                // A card that does not hang from the row leaves it in view.
                assert!(bounds.top() >= row.top() - screen_px(1.0) || !layout.covers(row) || bounds.bottom() > row.bottom(), "{y}");
            }
        }
        let pill = Bounds::new(point(screen_px(12.0), screen_px(500.0)), gpui::size(screen_px(236.0), px(PILL_H)));
        let bare = layout_above(3, false, pill, viewport);
        let footed = layout_above(3, true, pill, viewport);
        assert!(!bare.covers(pill) && footed.covers(pill));
        assert_eq!(bare.bounds.top(), footed.bounds.top());
        assert_eq!(bare.bounds.size.height, height_of(3, END_PAD));
        assert_eq!(bare.bounds.bottom(), pill.top() - px(ANCHOR_GAP));
        // Too little room over the pill: the card goes under it rather than over it.
        let high = Bounds::new(point(screen_px(12.0), screen_px(60.0)), pill.size);
        let under = layout_above(3, false, high, viewport);
        assert!(!under.covers(high) && under.bounds.top() >= high.bottom(), "{:?}", under.bounds);
        assert!(under.bounds.bottom() <= viewport.height - screen_px(MARGIN));
    }
}
