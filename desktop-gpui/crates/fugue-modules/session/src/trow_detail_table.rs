//! Table, Jira issue card, and MCP error detail renderers (FUG-553).
//!
//! All text is rendered as plain data (never Markdown). Copy CSV / Copy JSON buttons disable when
//! their copy payload is empty and show `copy_note`.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, FontWeight, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{JiraBody, McpErrorBody, TableBody, TableCellKind};
use ui_kit::{
    h_scroll, lucide, pill, plain_text, pressable, scroll_y, tabular_figures, Tokens, H_SCROLL_BAR_H, ICON_SM, LINE_CAPTION, RADIUS_MD,
    RADIUS_SM, SCROLL_MAX_TEXT, TEXT_CAPTION, TEXT_SM,
};

use crate::trow::Ctx;
use ui_kit::px;

/// Data table with Table/Raw toggle, Copy CSV/JSON, horizontal scroll, and tabular numbers.
pub fn table(item_id: &str, body: &TableBody, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let raw_mode = ctx.state.detail_cache().is_table_raw(item_id);
    let toggle_label = if raw_mode { &body.table_label } else { &body.raw_label };

    let mut header = h_flex()
        .min_h(px(28.0))
        .px_3()
        .py_1()
        .gap_2()
        .items_center()
        .flex_wrap()
        .border_b_1()
        .border_color(t.border_subtle)
        .child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(SharedString::from(body.rows_label.clone())));

    if !toggle_label.is_empty() {
        let btn = div()
            .id(SharedString::from(format!("table-mode:{item_id}")))
            .px_2()
            .py_0p5()
            .text_size(px(TEXT_CAPTION))
            .text_color(t.status_info)
            .child(SharedString::from(toggle_label.clone()));
        header = header.child(pressable(btn, ctx.toggle_detail_table_raw(item_id), cx));
    }

    if !body.csv_text.is_empty() && !body.copy_csv_label.is_empty() {
        let key = format!("table-csv:{item_id}");
        let copied = ctx.is_copied(&key);
        let label = if copied && !body.copied_csv_label.is_empty() { &body.copied_csv_label } else { &body.copy_csv_label };
        let btn = div()
            .id(SharedString::from(key.clone()))
            .px_2()
            .py_0p5()
            .text_size(px(TEXT_CAPTION))
            .text_color(if copied { t.status_success } else { t.fg_muted })
            .child(SharedString::from(label.clone()));
        header = header.child(pressable(btn, ctx.copy_text(&key, body.csv_text.clone()), cx));
    }

    if !body.json_text.is_empty() && !body.copy_json_label.is_empty() {
        let key = format!("table-json:{item_id}");
        let copied = ctx.is_copied(&key);
        let label = if copied && !body.copied_json_label.is_empty() { &body.copied_json_label } else { &body.copy_json_label };
        let btn = div()
            .id(SharedString::from(key.clone()))
            .px_2()
            .py_0p5()
            .text_size(px(TEXT_CAPTION))
            .text_color(if copied { t.status_success } else { t.fg_muted })
            .child(SharedString::from(label.clone()));
        header = header.child(pressable(btn, ctx.copy_text(&key, body.json_text.clone()), cx));
    }

    let content = if raw_mode { raw_table_view(item_id, &body.raw, cx) } else { grid_table_view(item_id, body, cx) };

    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.surface_base)
        .child(header)
        .child(content);

    for note in [&body.columns_note, &body.note, &body.copy_note] {
        if !note.is_empty() {
            card =
                card.child(div().px_3().pb_2().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(SharedString::from(note.clone())));
        }
    }
    card.into_any_element()
}

fn raw_table_view(item_id: &str, raw: &str, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let inner = div()
        .px_3()
        .py_2()
        .font_family(mono)
        .text_size(px(TEXT_SM))
        .line_height(px(LINE_CAPTION))
        .text_color(t.fg)
        .whitespace_nowrap()
        .child(plain_text(SharedString::from(format!("table-raw:{item_id}")), SharedString::from(raw.to_owned())));
    h_scroll(
        SharedString::from(format!("table-raw-x:{item_id}")),
        scroll_y(SharedString::from(format!("table-raw-y:{item_id}")), px(SCROLL_MAX_TEXT))
            .child(div().min_w_full().pb(px(H_SCROLL_BAR_H)).child(inner)),
    )
    .into_any_element()
}

fn grid_table_view(item_id: &str, body: &TableBody, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    if body.rows.is_empty() && !body.empty_note.is_empty() {
        return div()
            .px_3()
            .py_2()
            .text_size(px(TEXT_SM))
            .text_color(t.fg_subtle)
            .child(SharedString::from(body.empty_note.clone()))
            .into_any_element();
    }
    let mono = cx.theme().mono_font_family.clone();
    let mut grid = v_flex().min_w_full().pb(px(H_SCROLL_BAR_H));
    if !body.columns.is_empty() {
        let head_cells = body.columns.iter().map(|col| {
            div()
                .w(px(140.0))
                .flex_shrink_0()
                .px_2()
                .py_1()
                .text_size(px(TEXT_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.fg_muted)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(col.clone()))
        });
        grid = grid.child(h_flex().min_w_full().bg(t.fill_soft).border_b_1().border_color(t.border_subtle).children(head_cells));
    }
    for row in &body.rows {
        let cells = row.iter().map(|cell| {
            let color = match cell.kind {
                TableCellKind::Null => t.fg_subtle,
                _ => t.fg,
            };
            let mut el = div()
                .w(px(140.0))
                .flex_shrink_0()
                .px_2()
                .py_1()
                .font_family(mono.clone())
                .text_size(px(TEXT_SM))
                .text_color(color)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis();
            if cell.kind == TableCellKind::Number {
                el = el.font_features(tabular_figures());
            }
            el.child(SharedString::from(cell.text.clone()))
        });
        grid = grid.child(h_flex().min_w_full().border_b_1().border_color(t.border_subtle).children(cells));
    }
    h_scroll(
        SharedString::from(format!("table-x:{item_id}")),
        scroll_y(SharedString::from(format!("table-y:{item_id}")), px(SCROLL_MAX_TEXT)).child(grid),
    )
    .into_any_element()
}

/// Plain-text Jira issue card; status pill tinted by `status_category`.
pub fn jira(body: &JiraBody, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let (bg, fg) = match body.status_category.as_str() {
        "done" => (t.tone_success.bg, t.tone_success.fg),
        "in_progress" => (t.tone_info.bg, t.tone_info.fg),
        _ => (t.tone_neutral.bg, t.tone_neutral.fg),
    };
    let mut top = h_flex().gap_2().items_center().flex_wrap();
    if !body.key.is_empty() {
        top = top.child(
            div()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(TEXT_SM))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.fg)
                .child(SharedString::from(body.key.clone())),
        );
    }
    if !body.status_name.is_empty() {
        top = top.child(pill(body.status_name.clone(), bg, fg, cx));
    }
    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2()
        .gap_1()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.surface_base)
        .child(top);
    if !body.title.is_empty() {
        card = card.child(div().text_size(px(TEXT_SM)).text_color(t.fg).child(SharedString::from(body.title.clone())));
    }
    if !body.read_label.is_empty() {
        card = card.child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(SharedString::from(body.read_label.clone())));
    }
    card.into_any_element()
}

/// MCP error card with collapsible `details` and `raw` using host wording.
pub fn mcp_error(item_id: &str, body: &McpErrorBody, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let expanded = ctx.state.detail_cache().is_mcp_details_open(item_id);
    let has_more = !body.details.is_empty() || !body.raw.is_empty();

    let mut head = h_flex().gap_2().items_center().flex_wrap();
    if !body.error_label.is_empty() {
        head = head.child(pill(body.error_label.clone(), t.tone_danger.bg, t.tone_danger.fg, cx));
    }
    if !body.code.is_empty() {
        head = head.child(
            div().font_family(mono.clone()).text_size(px(TEXT_SM)).text_color(t.status_danger).child(SharedString::from(body.code.clone())),
        );
    }

    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2()
        .gap_2()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.tone_danger.bg)
        .child(head);
    if !body.message.is_empty() {
        let id = SharedString::from(format!("mcp-message:{item_id}"));
        card = card.child(div().text_size(px(TEXT_SM)).text_color(t.fg).child(plain_text(id, SharedString::from(body.message.clone()))));
    }
    if has_more {
        let toggle_text = if expanded { &body.hide_details_label } else { &body.show_details_label };
        if !toggle_text.is_empty() {
            let chevron = if expanded { Lucide::ChevronDown } else { Lucide::ChevronRight };
            let btn = h_flex()
                .id(SharedString::from(format!("mcp-toggle:{item_id}")))
                .px_1()
                .py_0p5()
                .gap_1()
                .items_center()
                .text_size(px(TEXT_CAPTION))
                .text_color(t.status_info)
                .child(lucide(chevron, ICON_SM, cx))
                .child(SharedString::from(toggle_text.clone()));
            card = card.child(pressable(btn, ctx.toggle_detail_mcp_details(item_id), cx));
        }
        if expanded {
            for (idx, (label, text)) in [(&body.details_label, &body.details), (&body.raw_label, &body.raw)].into_iter().enumerate() {
                if text.is_empty() {
                    continue;
                }
                let inner = div()
                    .px_2()
                    .py_1()
                    .font_family(mono.clone())
                    .text_size(px(TEXT_SM))
                    .line_height(px(LINE_CAPTION))
                    .text_color(t.fg)
                    .whitespace_nowrap()
                    .child(plain_text(SharedString::from(format!("mcp-text:{item_id}:{idx}")), SharedString::from(text.clone())));
                let scrolled = h_scroll(
                    SharedString::from(format!("mcp-x:{item_id}:{idx}")),
                    scroll_y(SharedString::from(format!("mcp-y:{item_id}:{idx}")), px(SCROLL_MAX_TEXT))
                        .child(div().min_w_full().pb(px(H_SCROLL_BAR_H)).child(inner)),
                );
                let section = v_flex()
                    .gap_1()
                    .overflow_hidden()
                    .rounded(px(RADIUS_SM))
                    .bg(t.surface_base)
                    .when(!label.is_empty(), |el| {
                        el.child(
                            div()
                                .px_2()
                                .pt_2()
                                .text_size(px(TEXT_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.fg_muted)
                                .child(SharedString::from(label.clone())),
                        )
                    })
                    .child(scrolled);
                card = card.child(section);
            }
        }
    }
    card.into_any_element()
}
