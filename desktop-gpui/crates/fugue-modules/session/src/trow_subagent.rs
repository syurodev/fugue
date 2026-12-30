//! Renders subagent-specific row types (`prompt`, `model`, `report`, `live`, `empty`) using host
//! wording (`SubagentWording`), and delegates all other row types to `trow::render` so T.U1-T.U4
//! and T.U6 renderers work identically inside the subagent detail view (FUG-555).

use fugue_store::{Shimmer, SubagentWording, TranscriptRowRecord};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, FontWeight, SharedString};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{
    running_dot, working_text, EmptyState, Tokens, COLUMN, GAP_MESSAGE, GAP_QUIET, RADIUS_CARD, TEXT_BODY, TEXT_CAPTION, TEXT_SM,
};

use crate::trow::{self, Ctx};
use ui_kit::px;

fn column(body: AnyElement, top: f32) -> AnyElement {
    div().w_full().pt(px(top)).flex().justify_center().child(div().w_full().max_w(px(COLUMN)).child(body)).into_any_element()
}

fn text_card(label: &str, text: &str, raised: bool, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let bg = if raised { t.surface_base } else { t.canvas_bg };
    v_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_1()
        .rounded(px(RADIUS_CARD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(bg)
        .when(!label.is_empty(), |el| {
            el.child(
                div()
                    .text_size(px(TEXT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.fg_muted)
                    .child(SharedString::from(label.to_owned())),
            )
        })
        .child(div().text_size(px(TEXT_BODY)).text_color(t.fg).child(SharedString::from(text.to_owned())))
        .into_any_element()
}

/// Renders one row inside a subagent run's transcript.
pub fn render(row: &TranscriptRowRecord, wording: &SubagentWording, ctx: &Ctx, cx: &App) -> AnyElement {
    // Vault-locked guard: never render prompt or report content when locked.
    if ctx.state.locked() && matches!(row.r#type.as_str(), "prompt" | "report") {
        return div().into_any_element();
    }
    let t = Tokens::of(cx);
    match row.r#type.as_str() {
        "prompt" => {
            if row.text.trim().is_empty() {
                return div().into_any_element();
            }
            column(text_card(&wording.prompt_label, &row.text, true, cx), GAP_MESSAGE)
        }
        "model" => {
            if row.label.trim().is_empty() {
                return div().into_any_element();
            }
            let prefix = if wording.model_prefix.is_empty() { String::new() } else { format!("{} ", wording.model_prefix) };
            let line = h_flex()
                .gap_1()
                .text_size(px(TEXT_SM))
                .when(!prefix.is_empty(), |el| el.child(div().text_color(t.fg_muted).child(SharedString::from(prefix))))
                .child(div().text_color(t.fg).child(SharedString::from(row.label.clone())));
            column(line.into_any_element(), GAP_QUIET)
        }
        "report" => {
            if row.text.trim().is_empty() {
                return div().into_any_element();
            }
            column(text_card(&wording.final_report_label, &row.text, false, cx), GAP_MESSAGE)
        }
        // The host words it; it is the run's live line.
        "live" => {
            let label = if row.active && !wording.running_label.is_empty() { Some(wording.running_label.clone()) } else { None };
            let line = h_flex()
                .gap_2()
                .items_center()
                .text_size(px(TEXT_SM))
                .text_color(t.fg_muted)
                .child(running_dot(cx))
                .when_some(label, |el, l| el.child(working_text("run-live-shimmer", l, *ctx.shimmer == Shimmer::LiveLine)));
            column(line.into_any_element(), GAP_QUIET)
        }
        "empty" => {
            let (title, description) = if row.active {
                (&wording.empty_running_title, &wording.empty_running_description)
            } else {
                (&wording.empty_idle_title, &wording.empty_idle_description)
            };
            let mut state = EmptyState::new(Lucide::Bot, title.clone());
            if !description.is_empty() {
                state = state.description(description.clone());
            }
            column(div().py_4().flex().justify_center().child(state).into_any_element(), GAP_MESSAGE)
        }
        _ => trow::render(row, ctx, cx),
    }
}
