//! The two frames of `agent_notices.rs` as they are drawn: the question with its buttons, and the banner with its
//! dismiss button and the table behind "Show changes". Ids carry the request, and a question's its reason, so that a
//! press on one is never a press on another.
//!
//! Purpose: draw. Owner: the app crate (FUG-515). Callers: `agent_notices.rs`.

use std::rc::Rc;

use fugue_store::{FieldChange, SlotKind, ALSO_SENT_NOTE, ENDPOINT_MARK, KEEP_MINE, MAY_MOVE_MARK, OTHER_MARK, TRUST_ANCHOR_MARK};
use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, App, Context, ElementId, Pixels, SharedString, Stateful};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, disclosure_button, in_sight, px, unfold, warning_line, Banner, BannerTone, ButtonKind, ChangeRow, ChangeTable, ControlSize,
    Press, Tokens, CHANGE_GROUP_SPACE, CHANGE_LIST_REACH, CHANGE_LIST_REACH_END, GAP_TIGHT, TEXT_SM,
};

use crate::agent_notices::Shown;
use crate::agent_notices_room::Answers;
use crate::frame::AppFrame;

/// An id that is this block's alone, so that a press cannot pass from one request's button to another's, nor from a
/// question to the one that takes its place.
fn own(name: &str, shown: &Shown) -> ElementId {
    let (unsaved, saved_item) = (u8::from(shown.reason.unsaved), u8::from(shown.reason.saved_item));
    ElementId::from(SharedString::from(format!("{name}:{}:{unsaved}{saved_item}", shown.request_id)))
}

/// The rows of the list, each under the caption of what it decides.
pub(crate) fn change_rows(changes: Vec<FieldChange>) -> Rc<[ChangeRow]> {
    // With no field that decides, the rows are one group, which needs no caption.
    let grouped = changes.iter().any(|change| change.trust_anchor || change.endpoint);
    let rows = changes.into_iter().map(|change| {
        let sent = if change.unsure { MAY_MOVE_MARK } else { ENDPOINT_MARK };
        let group = match (change.trust_anchor, change.endpoint) {
            (true, _) => Some(TRUST_ANCHOR_MARK),
            (false, true) => Some(sent),
            (false, false) => grouped.then_some(OTHER_MARK),
        };
        // A row stands under one caption: what else it decides is said under it.
        let also = (change.trust_anchor && change.endpoint).then_some(ALSO_SENT_NOTE);
        let notes = also.map(SharedString::from).into_iter().chain(change.notes.into_iter().map(SharedString::from)).collect();
        ChangeRow { label: change.label.into(), old: change.old, new: change.new, group: group.map(Into::into), notes }
    });
    rows.collect()
}

/// What the first line of a quiet banner keeps under its words.
const WORDS_ROOM: f32 = 4.0;
/// The least width of a question's buttons, so that the two are of one size.
const ANSWER_W: f32 = 96.0;

/// That saving drops a stored secret, or several.
fn secret_line(shown: &Shown, cx: &App) -> Option<impl IntoElement> {
    Some(warning_line(own("agent-secret", shown), shown.secret.clone()?, cx))
}

/// The line that says a newer draft took the place of another.
fn newer_line(shown: &Shown, cx: &App) -> Option<Stateful<gpui::Div>> {
    let words = shown.newer.clone()?;
    let colour = Tokens::of(cx).fg;
    let line = div().id(own("agent-newer", shown)).role(Role::Label).aria_label(words.clone()).w_full().min_w_0();
    Some(line.text_size(px(TEXT_SM)).text_color(colour).debug_selector(|| "agent-newer".into()).child(words))
}

/// The list, set down from the words over it as far as one of its groups stands from the next. `under_lines` where
/// lines are said about the block; with none, the words of the block keep some room under themselves already. The list
/// keeps its reach around its blocks.
fn over_table(table: ChangeTable, under_lines: bool) -> gpui::Div {
    let kept = CHANGE_LIST_REACH + if under_lines { 0.0 } else { WORDS_ROOM };
    div().w_full().min_w_0().pt(px(CHANGE_GROUP_SPACE - kept)).child(table)
}

/// What holds the list, wider than its column by the list's reach at each side, so that the blocks are in line with the
/// words and neither the ring nor the scrollbar is cut. Outside the box that rolls the list in and out, which clips.
fn reaching_out(content: impl IntoElement) -> gpui::Div {
    div().min_w_0().ml(px(-CHANGE_LIST_REACH)).mr(px(-CHANGE_LIST_REACH_END)).child(content)
}

/// What is said right under the words of a block: that a newer draft came, and what saving would cost.
fn said(shown: &Shown, cx: &App) -> Option<gpui::Div> {
    let (newer, secret) = (newer_line(shown, cx), secret_line(shown, cx));
    (newer.is_some() || secret.is_some()).then(|| v_flex().w_full().min_w_0().gap(px(GAP_TIGHT)).children(newer).children(secret))
}

pub(crate) fn question_frame(
    kind: SlotKind,
    shown: &Shown,
    answers: &Answers,
    live: bool,
    stacked: bool,
    table_h: Pixels,
    cx: &mut Context<AppFrame>,
) -> Banner {
    let answer = |name: &str, label: &'static str, said: bool, cx: &mut Context<AppFrame>| {
        let (id, reason) = (shown.request_id.clone(), shown.reason);
        let at = usize::from(!said);
        let button = button(own(name, shown), label, ButtonKind::Bordered, ControlSize::Compact).min_w(px(ANSWER_W)).tab_stop(live);
        let button = button.when(live, |el| {
            el.track_focus(&answers.handles[at]).on_click(cx.listener(move |this, _, _, cx| this.answer_agent(kind, &id, reason, said, cx)))
        });
        div()
            .relative()
            .debug_selector({
                let name = name.to_owned();
                move || name
            })
            .child(button)
            .children(live.then(|| answers.seek(at)).flatten())
    };
    // Neither is primary: to replace is a choice that loses something, and one the user did not set out to make.
    let (keep, yes) = (answer("agent-keep", KEEP_MINE, false, cx), answer("agent-yes", shown.yes.unwrap_or_default(), true, cx));
    let buttons = h_flex().w_full().flex_wrap().justify_end().gap_2().child(keep).child(yes);
    let lines = said(shown, cx);
    let table = (!shown.rows.is_empty()).then(|| {
        let table = ChangeTable::new(own("agent-asked", shown), shown.rows.clone(), table_h);
        table.total(shown.total).stacked(stacked).live(live)
    });
    let under = lines.is_some();
    let top = v_flex()
        .w_full()
        .min_w_0()
        .children(lines)
        .children(table.map(|table| reaching_out(over_table(table, under)).mb(px(-CHANGE_LIST_REACH))));
    let body = v_flex().w_full().min_w_0().gap_3().child(top).child(buttons);
    Banner::new(BannerTone::Warning, "").title(shown.words.clone()).quiet().body(body).inert(!live)
}

pub(crate) fn banner_frame(
    kind: SlotKind,
    shown: &Shown,
    table: Option<&(String, bool, Press)>,
    live: bool,
    stacked: bool,
    table_h: Pixels,
    cx: &mut Context<AppFrame>,
) -> Banner {
    let (open, press) = match table {
        Some((id, open, press)) if *id == shown.request_id => (*open, Some(*press)),
        _ => (false, None),
    };
    let mut banner = Banner::new(BannerTone::Info, shown.words.clone()).icon(Lucide::Bot).quiet().inert(!live);
    let id = shown.request_id.clone();
    let frame = cx.weak_entity();
    banner = banner.on_dismiss(own("agent-dismiss", shown), "Dismiss", move |_, _, cx| {
        let id = id.clone();
        frame
            .update(cx, |this, cx| {
                let requests = this.window_state.read(cx).agent().clone();
                requests.update(cx, |requests, cx| requests.dismiss(&id, cx));
            })
            .ok();
    });
    let control = (shown.total > 0).then(|| {
        let id = shown.request_id.clone();
        let label = if open { "Hide changes" } else { "Show changes" };
        let button = disclosure_button(own("agent-changes", shown), label, open, press, ControlSize::Compact);
        let button =
            button.tab_stop(live).when(live, |el| el.on_click(cx.listener(move |this, _, _, cx| this.toggle_agent_table(kind, &id, cx))));
        div().debug_selector(|| "agent-changes".into()).child(button)
    });
    if let Some(control) = control {
        banner = banner.trailing(control);
    }
    let lines = said(shown, cx);
    let under = lines.is_some();
    let table = (!shown.rows.is_empty() && in_sight(open, press)).then(|| {
        let table = ChangeTable::new(own("agent-filled", shown), shown.rows.clone(), table_h);
        let table = over_table(table.total(shown.total).stacked(stacked).live(live && open), under);
        unfold(own("agent-table", shown), open, table, press)
    });
    if lines.is_none() && table.is_none() {
        return banner;
    }
    // Under the last block as far as from its sides: the card keeps more than the list's reach under it.
    let table = table.map(|table| reaching_out(table).when(open, |el| el.mb(px(-(CHANGE_LIST_REACH - 1.0)))));
    banner.body(v_flex().w_full().min_w_0().children(lines).children(table))
}
