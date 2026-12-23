//! What the subagent card shows and where: a snapshot of the store, the card's fixed measures, and its header,
//! rows and footer (FUG-590). Everything a model wrote is drawn as plain truncated text, and behind a locked vault
//! only the state of each run is drawn.

use fugue_store::{SessionStore, SubagentNowBar, SubagentRun, SubagentsStore};
use gpui::prelude::*;
use gpui::{div, point, App, Bounds, Context, Div, ElementId, Entity, FontWeight, Pixels, Point, SharedString, Size};
use gpui_component::shimmer::ShimmerText;
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{
    icon_button, lucide, pill, pressable, px, ramp, screen_px, spinner, ButtonKind, ControlSize, Tokens, ICON_SM, TEXT_CAPTION, TEXT_SM,
};

use crate::subagent_card::SubagentCard;
use crate::subagents_header::{avatar, Face, Status, PILL_H, PILL_RUNS};
use crate::subagents_now_bar::now_bar_box;
use crate::tree_row::mark_letter;

const CARD_W: f32 = 320.0;
/// The room the card keeps to the edges of the window.
const MARGIN: f32 = 8.0;
const PAD: f32 = 10.0;
const HEAD_H: f32 = 52.0;
const ROW_H: f32 = 40.0;
/// The rows in view before the list scrolls.
const VISIBLE_ROWS: usize = 6;
/// The rows built at most; the rest are behind the slot's list.
const MAX_ROWS: usize = 50;
/// The footer with the Now bar, and the strip kept without it so that a press where the pill was meets no row.
const FOOT_H: f32 = 48.0;
const BLANK_FOOT_H: f32 = PILL_H;
const LEAD_AVATAR: f32 = 24.0;
const ROW_AVATAR: f32 = 20.0;
/// The x of the tree's trunk, under the lead, and of a row's avatar and text.
const TRUNK_X: f32 = PAD + LEAD_AVATAR / 2.0;
const AVATAR_X: f32 = TRUNK_X + 16.0;
const TEXT_X: f32 = AVATAR_X + ROW_AVATAR + 8.0;
const SLIDE: f32 = 10.0;
/// The most characters of a model's line that are laid out.
const MAX_LINE: usize = 160;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Finished,
    Failed,
    Stopped,
}

impl Phase {
    fn of(run: &SubagentRun) -> Self {
        match run.phase.as_str() {
            _ if run.is_active() => Self::Running,
            "finished" => Self::Finished,
            "failed" => Self::Failed,
            _ => Self::Stopped,
        }
    }
}

struct Row {
    id: String,
    title: SharedString,
    detail: SharedString,
    danger: bool,
    phase: Phase,
    face: Face,
}

/// One render's view of the store.
pub(crate) struct Card {
    /// The lead first, then the runs the pill shows.
    pub(crate) faces: Vec<Face>,
    pub(crate) overflow: Option<SharedString>,
    pub(crate) label: SharedString,
    pub(crate) tooltip: SharedString,
    title: SharedString,
    leads: SharedString,
    working: i64,
    rows: Vec<Row>,
    /// The runs not built.
    rest: usize,
    now: Option<SubagentNowBar>,
}

/// The first line of a text a model wrote, cut to a length worth laying out.
fn one_line(text: &str) -> SharedString {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(MAX_LINE) {
        Some((end, _)) => line[..end].to_owned().into(),
        None => line.to_owned().into(),
    }
}

fn face(run: &SubagentRun, locked: bool) -> Face {
    let status = match run.avatar.status.as_str() {
        "active" => Some(Status::Active),
        "danger" => Some(Status::Danger),
        _ => None,
    };
    // The initial is the first letter of the title, which is content.
    let initial = if locked { SharedString::default() } else { one_line(&run.avatar.initial) };
    Face::Run { initial, tint: run.avatar.tint, status }
}

impl Card {
    /// `None` when the session has no subagents. `with_rows` builds the card's rows; the closed pill needs none.
    pub(crate) fn read(
        store: &Entity<SubagentsStore>,
        sessions: &Entity<SessionStore>,
        session_id: &str,
        with_rows: bool,
        cx: &App,
    ) -> Option<Self> {
        let state = store.read(cx).state();
        let list = state.list();
        if list.total <= 0 {
            return None;
        }
        let locked = state.locked();
        let ordered = state.ordered_runs();
        let tree = sessions.read(cx).tree();
        let lead = tree.find_session(session_id).and_then(|(_, row)| mark_letter(row.vendor));
        let mut faces = vec![Face::Lead(lead)];
        faces.extend(ordered.iter().take(PILL_RUNS).map(|run| face(run, locked)));
        let rows = ordered
            .iter()
            .take(if with_rows { MAX_ROWS } else { 0 })
            .map(|run| {
                let phase = Phase::of(run);
                let (title, detail) = if locked {
                    (one_line(&run.phase_label), SharedString::default())
                } else {
                    (one_line(&run.title), one_line(&run.status_line))
                };
                Row { id: run.id.clone(), title, detail, danger: run.danger, phase, face: face(run, locked) }
            })
            .collect();
        let title = tree.session_label(session_id).filter(|_| !locked).map(|(title, _)| one_line(&title));
        let plural = if list.total == 1 { "" } else { "s" };
        let label = if list.aria_label.is_empty() { &list.headline } else { &list.aria_label };
        let tooltip = if list.tooltip.is_empty() { label } else { &list.tooltip };
        Some(Self {
            faces,
            overflow: (list.overflow > 0 && !list.overflow_label.is_empty()).then(|| list.overflow_label.clone().into()),
            label: label.clone().into(),
            tooltip: tooltip.clone().into(),
            title: title.unwrap_or_else(|| "Subagents".into()),
            leads: format!("leads {} subagent{plural}", list.total).into(),
            working: list.active_count,
            rows,
            rest: ordered.len().saturating_sub(MAX_ROWS),
            now: ordered.iter().find(|run| run.is_active()).and_then(|run| run.now.clone()).filter(|_| !locked),
        })
    }

    /// The rows that can take the keyboard: the runs, and the line that stands for the rest.
    pub(crate) fn row_count(&self) -> usize {
        self.rows.len() + usize::from(self.rest > 0)
    }

    /// Where the card's avatar `index` stands (the lead, then the rows) and how wide it is.
    pub(crate) fn avatar_place(&self, index: usize, card: Bounds<Pixels>, scrolled: Pixels) -> (Point<Pixels>, f32) {
        match index.checked_sub(1) {
            None => (card.origin + point(px(TRUNK_X), px(HEAD_H / 2.0)), LEAD_AVATAR),
            Some(row) => {
                let y = px(HEAD_H + ROW_H * row as f32 + ROW_H / 2.0) + scrolled;
                (card.origin + point(px(AVATAR_X + ROW_AVATAR / 2.0), y), ROW_AVATAR)
            }
        }
    }
}

/// The card's place in the window, and the height of its footer.
pub(crate) struct Layout {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) foot: f32,
}

/// The card stands on the pill's bottom left corner, kept inside the window, and is no taller than the room above.
pub(crate) fn layout(card: &Card, pill: Bounds<Pixels>, viewport: Size<Pixels>) -> Layout {
    let margin = px(MARGIN);
    let foot = if card.now.is_some() { FOOT_H } else { BLANK_FOOT_H };
    let width = px(CARD_W).min(viewport.width - margin * 2.0);
    let wanted = px(HEAD_H + ROW_H * card.row_count().min(VISIBLE_ROWS) as f32 + foot);
    let height = wanted.min(pill.bottom() - margin).max(px(HEAD_H + ROW_H + foot));
    let x = pill.origin.x.min(viewport.width - margin - width).max(margin);
    let y = (pill.bottom() - height).max(margin);
    Layout { bounds: Bounds::new(point(x, y), gpui::size(width, height)), foot }
}

/// Where the morph is when the content is drawn.
pub(crate) struct Frame {
    pub(crate) u: f32,
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) foot: f32,
}

fn mark(phase: Phase, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let slot = div().flex_shrink_0().size(px(ICON_SM)).flex().items_center().justify_center();
    match phase {
        Phase::Running => slot.child(spinner(ICON_SM, t.status_info)),
        Phase::Finished => slot.child(lucide(Lucide::CircleCheck, ICON_SM, cx).text_color(t.status_success)),
        Phase::Failed => slot.child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_danger)),
        Phase::Stopped => slot.child(lucide(Lucide::CircleMinus, ICON_SM, cx)),
    }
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

impl SubagentCard {
    pub(crate) fn body(&self, card: &Card, frame: Frame, cx: &mut Context<Self>) -> Div {
        let Frame { u, bounds, foot } = frame;
        let count = card.row_count();
        let rows: Vec<_> = (0..count).map(|ix| self.row(card, ix, ix + 1 == count, u, cx)).collect();
        let t = Tokens::of(cx);
        let footer = card.now.as_ref().map(|now| {
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(px(foot))
                .px(px(PAD))
                .pt_1()
                .opacity(ramp(u, 0.68, 1.0))
                .child(now_bar_box(now, cx))
        });
        // The trunk from under the lead to the first row.
        let trunk = div()
            .absolute()
            .left(px(TRUNK_X))
            .top(px((HEAD_H + LEAD_AVATAR) / 2.0))
            .h(px((HEAD_H - LEAD_AVATAR) / 2.0))
            .w(screen_px(1.0))
            .bg(t.fg_subtle)
            .opacity(ramp(u, 0.66, 0.96) * 0.4);
        div()
            .relative()
            .size_full()
            .child(trunk)
            .child(self.header(card, u, cx))
            .child(
                div()
                    .id("subagent-card-rows")
                    .absolute()
                    .left_0()
                    .top(px(HEAD_H))
                    .w_full()
                    .h(bounds.size.height - px(HEAD_H + foot))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
            .children(footer)
    }

    fn header(&self, card: &Card, u: f32, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx);
        let (fg, muted, tone) = (t.fg, t.fg_muted, t.tone_info);
        let shown = ramp(u, 0.6, 0.92);
        let working = (card.working > 0).then(|| pill(format!("{} at work", card.working), tone.bg, tone.fg, cx));
        let title = div()
            .id("subagent-card-title")
            .flex_1()
            .min_w_0()
            .px_1()
            .child(div().truncate().text_size(px(TEXT_SM)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(card.title.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(muted)
                    .child(div().truncate().child(card.leads.clone()))
                    .children(working.map(|badge| div().flex_shrink_0().child(badge))),
            );
        let this = cx.weak_entity();
        let title = pressable(
            title,
            move |cx| {
                this.update(cx, |this, cx| this.open_list(cx)).ok();
            },
            cx,
        );
        let close = icon_button(
            "subagent-card-close",
            ButtonKind::Ghost,
            Lucide::X,
            "Close",
            ControlSize::Compact,
            cx,
            cx.listener(|this, _, window, cx| this.close(Some(window), cx)),
        );
        let lead = card.faces.first().filter(|_| u >= 1.0).map(|face| avatar(face, px(LEAD_AVATAR), 0.0, cx));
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

    fn row(&self, card: &Card, ix: usize, last: bool, u: f32, cx: &mut Context<Self>) -> Div {
        let start = 0.6 + 0.03 * ix.min(VISIBLE_ROWS - 1) as f32;
        let shown = ramp(u, start, start + 0.25);
        let slide = px(-SLIDE * (1.0 - shown));
        let t = Tokens::of(cx);
        let (fg, muted, danger) = (t.fg, t.fg_muted, t.status_danger);
        let run = card.rows.get(ix);
        let title: SharedString = match run {
            Some(run) => run.title.clone(),
            None => format!("{} more in the list", card.rest).into(),
        };
        let shimmer = run.is_some_and(|run| run.phase == Phase::Running && !run.detail.is_empty());
        let title = div().truncate().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(fg).map(|el| {
            if shimmer {
                el.child(ShimmerText::new(title).id(("subagent-card-shimmer", ix)))
            } else {
                el.child(title)
            }
        });
        let detail = run.filter(|run| !run.detail.is_empty()).map(|run| {
            div().truncate().text_size(px(TEXT_CAPTION)).text_color(if run.danger { danger } else { muted }).child(run.detail.clone())
        });
        // In flight, the avatars the pill shows are drawn above the card, not here.
        let landed = run.filter(|_| u >= 1.0 || ix >= PILL_RUNS);
        let circle = landed.map(|run| avatar(&run.face, px(ROW_AVATAR), 0.0, cx));
        let content = div()
            .id(ElementId::Integer(ix as u64))
            .track_focus(&self.rows[ix])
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
            .children(run.map(|run| mark(run.phase, cx)));
        let id = run.map(|run| run.id.clone());
        let this = cx.weak_entity();
        let content = pressable(
            content,
            move |cx| {
                this.update(cx, |this, cx| match &id {
                    Some(id) => this.open_run(id.clone(), cx),
                    None => this.open_list(cx),
                })
                .ok();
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
}
