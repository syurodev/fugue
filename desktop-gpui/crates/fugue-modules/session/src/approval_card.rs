//! An approval card (FUG-416): the host's card drawn as it is. Title, worker, risk pill, summary, the preview and its
//! hidden-character warning, "Show full", the action buttons in the host's order and emphasis, and the host's failure inline.
//!
//! The card words nothing about risk or about what an answer does; the only text of its own is "Show full" / "Show less", the
//! hidden-characters sentence, "Answering..." and the failure fallbacks (`answer_failure_text`). Every text is drawn literally,
//! never decoded. Buttons act on click only: no shortcut answers a card, and the composer's Enter never reaches one.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Entity, IntoElement, SharedString};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_kit::{button, lucide, pill, ButtonKind, ControlSize, Tokens, Tone, ICON_MD, RADIUS_CARD, TEXT_BODY, TEXT_SM};
use fugue_store::{answer_failure_text, ApprovalEntry, ApprovalsStore, CardAction, Emphasis, RiskTone};

use crate::approval_preview;

fn tone_of(tone: RiskTone, t: &Tokens) -> (Tone, gpui::Hsla) {
    match tone {
        RiskTone::Danger => (t.tone_danger, t.status_danger),
        RiskTone::Warning => (t.tone_warning, t.status_warning),
        RiskTone::Info => (t.tone_info, t.status_info),
    }
}

fn kind_of(emphasis: Emphasis) -> ButtonKind {
    match emphasis {
        Emphasis::Primary => ButtonKind::Primary,
        Emphasis::Secondary => ButtonKind::Secondary,
        Emphasis::Bordered => ButtonKind::Bordered,
        Emphasis::Danger => ButtonKind::Danger,
    }
}

fn action_button(entry: &ApprovalEntry, action: &CardAction, store: &Entity<ApprovalsStore>) -> AnyElement {
    let id = SharedString::from(format!("approval-{}-{}", entry.request.request_id, action.id));
    let (store, request_id, action_id) = (store.clone(), entry.request.request_id.clone(), action.id.clone());
    let mut b = button(id, SharedString::from(action.label.clone()), kind_of(action.emphasis), ControlSize::Compact)
        // Every button of a card is off while a click is in flight, so a double click sends one answer.
        .disabled(entry.busy())
        .on_click(move |_, _, cx| store.update(cx, |s, cx| s.answer(&request_id, &action_id, cx)));
    if !action.explanation.is_empty() {
        b = b.tooltip(SharedString::from(action.explanation.clone()));
    }
    b.into_any_element()
}

/// A question or select request: a read-only row with the host's wording (its `prompt` already reads "Asked you: ..."). Answering
/// it belongs to the Inbox.
pub fn read_only(entry: &ApprovalEntry, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let card = &entry.request.card;
    h_flex()
        .w_full()
        .gap_2()
        .px_3()
        .py_2()
        .items_start()
        .rounded(px(RADIUS_CARD))
        .bg(t.tone_warning.bg)
        .text_color(t.fg)
        .text_size(px(TEXT_BODY))
        .child(div().min_w_0().child(SharedString::from(card.prompt.clone())))
        .into_any_element()
}

fn header(entry: &ApprovalEntry, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let card = &entry.request.card;
    let (tone, strong) = tone_of(card.risk.tone, t);
    let icon_color = if card.risk.careful { strong } else { t.icon_muted };
    let mut title =
        h_flex().min_w_0().flex_wrap().gap_2().items_center().child(lucide(Lucide::ShieldAlert, ICON_MD, cx).text_color(icon_color));
    if !card.title.is_empty() {
        title = title.child(
            div()
                .text_size(px(TEXT_BODY))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(t.fg)
                .child(SharedString::from(card.title.clone())),
        );
    }
    if !card.worker_label.is_empty() {
        title = title.child(pill(SharedString::from(card.worker_label.clone()), t.tone_neutral.bg, t.tone_neutral.fg, cx));
    }
    let risk = (!card.risk.label.is_empty()).then(|| {
        // A careful request's pill is the strong tone, so it reads before the buttons do.
        if card.risk.careful {
            pill(SharedString::from(card.risk.label.clone()), strong, t.canvas_bg, cx)
        } else {
            pill(SharedString::from(card.risk.label.clone()), tone.bg, tone.fg, cx)
        }
    });
    h_flex().w_full().gap_2().items_center().justify_between().child(title).children(risk)
}

fn warning(text: &'static str, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    h_flex()
        .gap_2()
        .px_2()
        .py_1()
        .items_start()
        .rounded(px(RADIUS_CARD))
        .bg(t.tone_warning.bg)
        .text_color(t.tone_warning.fg)
        .text_size(px(TEXT_SM))
        .child(lucide(Lucide::TriangleAlert, ICON_MD, cx).text_color(t.tone_warning.fg))
        .child(div().min_w_0().child(text))
}

/// The full approval card of a confirm request.
pub fn card(entry: &ApprovalEntry, store: &Entity<ApprovalsStore>, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let request = &entry.request;
    let card = &request.card;
    let (_, strong) = tone_of(card.risk.tone, t);
    let border = if card.risk.careful { strong } else { t.border_subtle };
    let mut body = v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .p_4()
        .rounded(px(RADIUS_CARD))
        .border_1()
        .border_color(border)
        .bg(t.surface_base)
        .child(header(entry, cx));
    if !card.summary.is_empty() {
        body = body.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(card.summary.clone())));
    }
    body = body.children(approval_preview::preview(entry, store, cx));
    if card.preview.has_hidden_characters {
        body = body.child(warning(approval_preview::HIDDEN_CHARACTERS, cx));
    }
    if card.preview.has_rtl_characters {
        body = body.child(warning(approval_preview::RTL_CHARACTERS, cx));
    }
    let buttons = card.actions.iter().map(|a| action_button(entry, a, store));
    let mut row = h_flex().w_full().gap_2().flex_wrap().items_center().children(buttons);
    if entry.busy() {
        row = row.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child("Answering\u{2026}"));
    }
    body = body.child(row);
    // The scope of a grant, and the vendor's own wording of a wider one, read inline and not only in a tooltip.
    for action in card.actions.iter().filter(|a| !a.explanation.is_empty()) {
        body = body.child(
            h_flex()
                .gap_1()
                .flex_wrap()
                .text_size(px(TEXT_SM))
                .text_color(t.fg_muted)
                .child(div().font_weight(gpui::FontWeight::MEDIUM).child(SharedString::from(action.label.clone())))
                .child(SharedString::from(action.explanation.clone())),
        );
    }
    if let Some(code) = &entry.error {
        body = body.child(div().text_size(px(TEXT_SM)).text_color(t.status_danger).child(answer_failure_text(code)));
    }
    body.into_any_element()
}
