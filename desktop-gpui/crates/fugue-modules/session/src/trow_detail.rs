//! Inline detail view for opened transcript rows (FUG-553).
//!
//! Renders every `DetailBody` variant from the host's `TranscriptItemDetailResponse` without
//! hardcoding any English UI strings where the host provides them.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::{h_flex, v_flex};

use fugue_store::{DetailBody, DetailCut, DetailState, ItemDetail};
use ui_kit::{plain_text, pressable, Tokens, RADIUS_SM, TEXT_CAPTION, TEXT_SM};

use crate::trow::Ctx;
use crate::trow_colours;
use crate::{trow_detail_blocks, trow_detail_diff, trow_detail_table};
use ui_kit::px;

/// Renders the inline detail card under an open row.
pub fn render(item_id: &str, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let spec = ctx.state.item(item_id).map(|i| &i.spec);
    let loading_label = spec.map(|s| s.detail_loading_label.as_str()).unwrap_or("");
    let failed_label = spec.map(|s| s.detail_failed_label.as_str()).unwrap_or("");

    let body = match ctx.state.detail(item_id) {
        None | Some(DetailState::Loading) | Some(DetailState::NotStoredYet) => {
            div().text_size(px(TEXT_SM)).text_color(t.fg_subtle).child(SharedString::from(loading_label.to_owned())).into_any_element()
        }
        Some(DetailState::Failed) => {
            div().text_size(px(TEXT_SM)).text_color(t.status_danger).child(SharedString::from(failed_label.to_owned())).into_any_element()
        }
        Some(DetailState::Loaded(detail)) => loaded(item_id, detail, ctx, cx),
    };

    // Inside the width: a margin beside `w_full` would push the cards past the right edge of the column.
    v_flex().w_full().min_w_0().mt_1().pl_6().gap_2().child(body).into_any_element()
}

fn loaded(item_id: &str, detail: &ItemDetail, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    if detail.content_locked {
        return div()
            .px_3()
            .py_2()
            .rounded(px(RADIUS_SM))
            .bg(t.fill_soft)
            .text_size(px(TEXT_SM))
            .text_color(t.fg_subtle)
            .child(SharedString::from(detail.locked_note.clone()))
            .into_any_element();
    }

    let mut out = v_flex().w_full().min_w_0().gap_2();
    if !detail.reason.is_empty() {
        let reason = plain_text(SharedString::from(format!("reason:{item_id}")), SharedString::from(detail.reason.clone()));
        out = out.child(div().text_size(px(TEXT_SM)).text_color(t.status_danger).child(reason));
    }
    if let Some(input) = &detail.input {
        if !input.text.is_empty() {
            out =
                out.child(trow_detail_blocks::text_block(&format!("{item_id}:input"), &input.label, &input.text, &detail.labels, ctx, cx));
        }
    }
    if let Some(body) = &detail.body {
        let el = match body {
            DetailBody::Diff(diff) => trow_detail_diff::render(item_id, diff, &detail.labels, ctx, cx),
            DetailBody::Terminal(term) => trow_detail_blocks::terminal(item_id, &detail.title, term, &detail.labels, ctx, cx),
            DetailBody::Entries(entries) => trow_detail_blocks::entries(item_id, entries, cx),
            DetailBody::Report(text) => trow_detail_blocks::text_block(item_id, &text.label, &text.text, &detail.labels, ctx, cx),
            DetailBody::Fetched(fetched) => trow_detail_blocks::fetched(item_id, fetched, &detail.labels, ctx, cx),
            DetailBody::Json(text) => trow_detail_blocks::text_block(item_id, &text.label, &text.text, &detail.labels, ctx, cx),
            DetailBody::Table(table) => trow_detail_table::table(item_id, table, ctx, cx),
            DetailBody::Jira(jira) => trow_detail_table::jira(jira, cx),
            DetailBody::McpError(err) => trow_detail_table::mcp_error(item_id, err, ctx, cx),
            DetailBody::Text(text) => {
                // The output of a read is the file, unless the read failed.
                let read = ctx.state.item(item_id).filter(|item| item.spec.verb == "read" && detail.reason.is_empty());
                let spans = read.map_or_else(Vec::new, |item| trow_colours::file(item_id, &item.spec.path, &text.text, cx));
                trow_detail_blocks::coloured_block(item_id, &text.label, &text.text, spans, &detail.labels, ctx, cx)
            }
        };
        out = out.child(el);
    }
    if let Some(cut) = &detail.cut {
        out = out.child(cut_row(item_id, cut, ctx, cx));
    }
    out.into_any_element()
}

/// Shows the host's cut note and, when available, a button asking for `full = true`.
pub fn cut_row(item_id: &str, cut: &DetailCut, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mut row = h_flex().gap_2().items_center().flex_wrap();
    if !cut.note.is_empty() {
        row = row.child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(SharedString::from(cut.note.clone())));
    }
    if !cut.show_full_label.is_empty() {
        let btn = div()
            .id(SharedString::from(format!("detail-full:{item_id}")))
            .px_2()
            .py_0p5()
            .text_size(px(TEXT_CAPTION))
            .text_color(t.status_info)
            .child(SharedString::from(cut.show_full_label.clone()));
        row = row.child(pressable(btn, ctx.request_full(item_id), cx));
    }
    row.into_any_element()
}
