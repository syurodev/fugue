//! The row of a SendMessage that resumed a subagent (FUG-592): the host's words name the run and its state, and a press
//! opens that run. The call's own detail stays behind the chevron, a press target of its own.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{tool_default_open, tool_toggle_key, ItemRec};
use ui_kit::px;
use ui_kit::{chevron_slot, icon_slot, in_sight, pressable, unfold, Tokens, LINE_QUIET, TEXT_SM};

use crate::trow::{Ctx, OpenRunFn};
use crate::trow_detail;

pub fn line(item_id: &str, item: &ItemRec, open_run: OpenRunFn, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let spec = Arc::clone(&item.spec);
    let open = spec.opens && ctx.state.tool_is_open(item_id);
    let press = ctx.state.pressed(&tool_toggle_key(item_id));
    let lead = if spec.opens {
        let key = tool_toggle_key(item_id);
        let chevron = chevron_slot(open, press);
        let toggle = div().id(ElementId::from(SharedString::from(key.clone()))).flex_shrink_0().child(chevron);
        pressable(toggle, ctx.toggler(&key, tool_default_open(item)), cx).into_any_element()
    } else {
        icon_slot(Lucide::Bot, false, cx).into_any_element()
    };
    let text = |s: &str| div().text_size(px(TEXT_SM)).child(SharedString::from(s.to_owned()));
    let state_color = if spec.result_danger { t.status_danger } else { t.fg_muted };
    let run = spec.resumed_run_id.clone();
    let target = h_flex()
        .id(ElementId::from(SharedString::from(format!("resumed:{item_id}"))))
        .flex_1()
        .min_w_0()
        .min_h(px(LINE_QUIET))
        .px_1()
        .gap_2()
        .items_center()
        .child(text(&spec.label).flex_shrink_0().font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg_muted))
        .child(text(&spec.object).min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(t.fg))
        .child(text(&spec.status_line).flex_shrink_0().text_color(state_color))
        .child(icon_slot(Lucide::ArrowUpRight, false, cx));
    let header = h_flex().w_full().min_w_0().px_1().gap_1().items_center().child(lead).child(pressable(
        target,
        move |cx| open_run(run.clone(), cx),
        cx,
    ));
    let detail = in_sight(open, press).then(|| {
        let id = SharedString::from(format!("unfold:{item_id}"));
        unfold(id, open, trow_detail::render(item_id, ctx, cx), press)
    });
    v_flex().w_full().min_w_0().child(header).children(detail).into_any_element()
}
