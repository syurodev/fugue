//! The row of what another agent sent, a subagent's report or a message (FUG-677): a quiet line closed until pressed,
//! its text plain, and a control of its own that opens the sender's run.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{TranscriptRowRecord, TranscriptSubagentReportRow};
use ui_kit::{px, Tokens, LINE_QUIET};

use crate::trow::Ctx;
use crate::trow_quiet::{draw, text_of, Quiet, Tone};
use crate::trow_tasks::action_button;

/// What another agent sent (a subagent's report or message): closed until pressed, its text plain, and a control of
/// its own that opens the sender's run.
pub fn line(r: &TranscriptSubagentReportRow, row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mut q = Quiet::new(Lucide::Bot, r.title.clone());
    q.detail = r.sender.clone();
    if r.locked && !r.locked_label.is_empty() {
        q.trail(r.locked_label.clone(), Tone::Quiet);
    }
    q.head = text_of(&r.text);
    q.note = text_of(&r.note);
    q.key = q.head.map(|_| format!("report:{}", row.item_id));
    let line = draw(q, ctx, cx);
    let Some(open_run) = ctx.open_run.clone().filter(|_| !r.run_id.is_empty() && !r.open_label.is_empty()) else { return line };
    let (id, run) = (ElementId::from(SharedString::from(format!("report-run:{}", row.item_id))), r.run_id.clone());
    let open = action_button(id, r.open_label.clone(), false, false, move |cx| open_run(run.clone(), cx), cx);
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .items_start()
        .child(div().flex_1().min_w_0().child(line))
        // As high as the line, so that the button stays beside it when the text is open.
        .child(h_flex().flex_shrink_0().min_h(px(LINE_QUIET)).items_center().text_color(t.fg_muted).child(open))
        .into_any_element()
}
