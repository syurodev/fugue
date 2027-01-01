//! The row of what another agent sent, a subagent's report or a message (FUG-677): a quiet line closed until pressed.
//! Its text is read when it opens, as a tool's is, and is drawn plain. A control of its own opens the sender's run.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{tool_toggle_key, TranscriptRowRecord, TranscriptSubagentReportRow};
use ui_kit::{chevron_slot, icon_slot, in_sight, pressable, px, unfold, Tokens, LINE_QUIET, TEXT_SM};

use crate::trow::Ctx;
use crate::trow_detail;
use crate::trow_tasks::action_button;

pub fn line(r: &TranscriptSubagentReportRow, row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let item_id = row.item_id.as_str();
    let opens = ctx.state.item(item_id).is_some_and(|item| item.spec.opens);
    let key = tool_toggle_key(item_id);
    let open = opens && ctx.state.tool_is_open(item_id);
    let press = ctx.state.pressed(&key);
    let lead = if opens { chevron_slot(open, press) } else { icon_slot(Lucide::Bot, false, cx) };
    let text = |s: &str| div().text_size(px(TEXT_SM)).child(SharedString::from(s.to_owned()));
    let title = text(&r.title).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg_muted);
    // With no sender the title is the whole line, and may be a sentence that wraps.
    let title = if r.sender.is_empty() { title.min_w_0().flex_1() } else { title.flex_shrink_0() };
    let sender = (!r.sender.is_empty())
        .then(|| text(&r.sender).min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(t.fg_subtle));
    let locked = (r.locked && !r.locked_label.is_empty()).then(|| text(&r.locked_label).flex_shrink_0().text_color(t.fg_subtle));
    let head = h_flex()
        .flex_1()
        .min_w_0()
        .min_h(px(LINE_QUIET))
        .px_1()
        .gap_2()
        .items_center()
        .child(lead)
        .child(title)
        .children(sender)
        .children(locked);
    let head = if opens {
        pressable(head.id(ElementId::from(SharedString::from(key.clone()))), ctx.toggler(&key, false), cx).into_any_element()
    } else {
        head.into_any_element()
    };
    let run = (!r.run_id.is_empty() && !r.open_label.is_empty()).then(|| r.run_id.clone());
    let button = ctx.open_run.clone().zip(run).map(|(open_run, run)| {
        let id = ElementId::from(SharedString::from(format!("report-run:{item_id}")));
        action_button(id, r.open_label.clone(), false, false, move |cx| open_run(run.clone(), cx), cx)
    });
    let header = h_flex().w_full().min_w_0().gap_2().items_center().child(head).children(button);
    let body = in_sight(open, press).then(|| {
        let id = SharedString::from(format!("unfold:{item_id}"));
        unfold(id, open, trow_detail::render(item_id, ctx, cx), press)
    });
    v_flex().w_full().min_w_0().child(header).children(body).into_any_element()
}
