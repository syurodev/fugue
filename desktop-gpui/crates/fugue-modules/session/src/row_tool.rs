//! A tool call row: icon, label and a muted detail, collapsed by default; a click shows the output.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, App, ElementId, IntoElement};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{Tool, ToolIcon};
use ui_kit::px;
use ui_kit::{lucide, plain_text, Tokens, ICON_SM, RADIUS_SM};

fn icon(kind: ToolIcon) -> Lucide {
    match kind {
        ToolIcon::Terminal => Lucide::Terminal,
        ToolIcon::File => Lucide::FileText,
        ToolIcon::Search => Lucide::Search,
        ToolIcon::Edit => Lucide::Pencil,
    }
}

pub fn render(id: u64, tool: &Arc<Tool>, expanded: bool, on_toggle: impl Fn(&mut App) + 'static, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let chevron = if expanded { Lucide::ChevronDown } else { Lucide::ChevronRight };
    let row = h_flex()
        .id(ElementId::from(("tool", id)))
        .h(px(28.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .hover(|s| s.bg(t.fill_soft))
        .on_click(move |_, _, cx| on_toggle(cx))
        .child(lucide(chevron, ICON_SM, cx))
        .child(lucide(icon(tool.icon), ICON_SM, cx))
        .child(div().text_size(px(12.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg_muted).child(tool.label.clone()))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.0))
                .text_color(t.fg_subtle)
                .child(tool.detail.clone()),
        );
    v_flex().w_full().child(row).when(expanded, |el| {
        el.child(
            div()
                .mt_1()
                .ml_6()
                .px_3()
                .py_2()
                .rounded(px(RADIUS_SM))
                .bg(t.fill_soft)
                .font_family(mono)
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(t.fg_muted)
                .child(plain_text(("tool-output", id), tool.output.clone())),
        )
    })
}
