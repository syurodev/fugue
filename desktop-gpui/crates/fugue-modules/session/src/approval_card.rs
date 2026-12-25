//! An approval card (FUG-416): the host's card drawn as it is. Title, worker, risk pill, summary, the preview and its
//! hidden-character warning, "Show full", the action buttons in the host's order and emphasis, and the host's failure inline.
//!
//! The card words nothing about risk or about what an answer does; the only text of its own is "Show full" / "Show less", the
//! hidden-characters sentence, "Answering..." and the failure fallbacks (`answer_failure_text`). Every text is drawn literally,
//! never decoded. Buttons act on click only: no shortcut answers a card, and the composer's Enter never reaches one.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, Entity, IntoElement, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{answer_failure_text, ApprovalEntry, ApprovalsStore, CardAction, CardKind, Emphasis, RiskTone};
use ui_kit::{button, lucide, pill, scroll_y, ButtonKind, ControlSize, Tokens, Tone, ICON_MD, RADIUS_CARD, TEXT_BODY, TEXT_SM};

use crate::approval_preview;
use ui_kit::px;

pub(crate) fn tone_of(tone: RiskTone, t: &Tokens) -> (Tone, gpui::Hsla) {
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

/// `store` is `None` for a card that is leaving: its buttons are off and hold nothing to press.
fn action_button(entry: &ApprovalEntry, action: &CardAction, store: Option<&Entity<ApprovalsStore>>) -> AnyElement {
    let id = SharedString::from(format!("approval-{}-{}-{}", entry.request.request_id, entry.request.incarnation, action.id));
    let mut b = button(id, SharedString::from(action.label.clone()), kind_of(action.emphasis), ControlSize::Compact)
        // Every button of a card is off while a click is in flight, so a double click sends one answer.
        .disabled(entry.busy() || store.is_none())
        .tab_stop(false);
    if let Some(store) = store {
        let (store, request_id, action_id) = (store.clone(), entry.request.request_id.clone(), action.id.clone());
        b = b.on_click(move |_, _, cx| store.update(cx, |s, cx| s.answer(&request_id, &action_id, cx)));
    }
    if !action.explanation.is_empty() && store.is_some() {
        b = b.tooltip(SharedString::from(action.explanation.clone()));
    }
    let selector = format!("approval-{}-{}", entry.request.request_id, action.id);
    div().debug_selector(move || selector).child(b).into_any_element()
}

/// What opens the Inbox on this request.
pub type OpenInbox = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A question or team proposal request: a read-only row with the host's wording (its `prompt` already reads "Asked you: ...").
/// A question is answered in the Inbox: its row carries a link that opens the Inbox on this request.
pub fn read_only(entry: &ApprovalEntry, open: Option<OpenInbox>, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let card = &entry.request.card;
    // Without `open` the row is leaving: its link stands as it was and answers nothing.
    let link = (card.kind == CardKind::Question).then(|| {
        let id = format!("approval-inbox-{}", entry.request.request_id);
        let link = button(id, "Answer in Inbox", ButtonKind::Secondary, ControlSize::Compact);
        match open {
            Some(open) => link.on_click(move |event, window, cx| open(event, window, cx)),
            None => link.disabled(true).tab_stop(false),
        }
    });
    h_flex()
        .w_full()
        .gap_2()
        .px_3()
        .py_2()
        .items_start()
        .justify_between()
        .rounded(px(RADIUS_CARD))
        .bg(t.tone_warning.bg)
        .text_color(t.fg)
        .text_size(px(TEXT_BODY))
        .child(div().min_w_0().child(SharedString::from(card.prompt.clone())))
        .children(link)
        .into_any_element()
}

pub(crate) fn header(entry: &ApprovalEntry, cx: &App) -> impl IntoElement {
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

/// The head of a question or proposal card: the host's kind line ("Agent question") and the worker's label.
pub(crate) fn heading_line(entry: &ApprovalEntry, icon: Lucide, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let card = &entry.request.card;
    let mut line = h_flex().min_w_0().flex_wrap().gap_2().items_center().child(lucide(icon, ICON_MD, cx).text_color(t.icon_muted)).child(
        div()
            .text_size(px(TEXT_BODY))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(t.fg)
            .child(SharedString::from(card.heading.clone())),
    );
    if !card.worker_label.is_empty() {
        line = line.child(pill(SharedString::from(card.worker_label.clone()), t.tone_neutral.bg, t.tone_neutral.fg, cx));
    }
    line
}

pub(crate) fn warning(text: &'static str, cx: &App) -> impl IntoElement {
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

/// The scope of a grant, and the vendor's own wording of a wider one, read inline and not only in a tooltip.
fn scope_lines(card: &fugue_store::ApprovalCard, t: &Tokens) -> Vec<AnyElement> {
    card.actions
        .iter()
        .filter(|a| !a.explanation.is_empty())
        .map(|action| {
            h_flex()
                .gap_1()
                .flex_wrap()
                .text_size(px(TEXT_SM))
                .text_color(t.fg_muted)
                .child(div().font_weight(gpui::FontWeight::MEDIUM).child(SharedString::from(action.label.clone())))
                .child(SharedString::from(action.explanation.clone()))
                .into_any_element()
        })
        .collect()
}

/// The full approval card of a confirm request. With `max_h` the card is at most that tall: the title, the warnings, the
/// wording, the preview and the scope lines are one body that scrolls, and only the action row and the failure are a footer
/// that never shrinks, so the buttons are always in view (FUG-420). `None` lays it out freely (the Inbox). With `live`
/// false the card is on its way out and answers nothing.
pub fn card(entry: &ApprovalEntry, store: &Entity<ApprovalsStore>, max_h: Option<gpui::Pixels>, live: bool, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let request = &entry.request;
    let card = &request.card;
    let (_, strong) = tone_of(card.risk.tone, t);
    let border = if card.risk.careful { strong } else { t.border_subtle };
    let shell = v_flex().w_full().min_w_0().gap_3().p_4().rounded(px(RADIUS_CARD)).border_1().border_color(border).bg(t.surface_base);
    let mut warnings = Vec::new();
    if card.has_hidden_characters {
        warnings.push(warning(approval_preview::HIDDEN_CHARACTERS, cx).into_any_element());
    }
    if card.has_rtl_characters {
        warnings.push(warning(approval_preview::RTL_CHARACTERS, cx).into_any_element());
    }
    if card.mixed_script {
        warnings.push(warning(approval_preview::MIXED_SCRIPT, cx).into_any_element());
    }
    let capped = max_h.is_some();
    let mut head = v_flex().w_full().min_w_0().gap_3().child(header(entry, cx));
    // The warnings are about the input the user is asked to allow: in a capped card they open the body, under the title.
    if capped {
        head = head.children(warnings.drain(..));
    }
    // A select request carries its wording as the prompt; a confirm request, as the summary.
    if !card.prompt.is_empty() {
        head = head.child(div().text_size(px(TEXT_BODY)).text_color(t.fg).child(SharedString::from(card.prompt.clone())));
    }
    if !card.summary.is_empty() {
        head = head.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(card.summary.clone())));
    }
    head = head.children(approval_preview::preview(entry, live.then_some(store), capped, cx)).children(warnings);
    let buttons = card.actions.iter().map(|a| action_button(entry, a, live.then_some(store)));
    let mut row = h_flex().w_full().gap_2().flex_wrap().items_center().children(buttons);
    if entry.busy() {
        row = row.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(card.answering_label.clone())));
    }
    let mut foot = v_flex().w_full().min_w_0().gap_3().child(row);
    if capped {
        head = head.children(scope_lines(card, t));
    } else {
        foot = foot.children(scope_lines(card, t));
    }
    if let Some(code) = &entry.error {
        foot = foot.child(div().text_size(px(TEXT_SM)).text_color(t.status_danger).child(answer_failure_text(code)));
    }
    match max_h {
        Some(h) => {
            let body = scroll_y(format!("approval-body-{}", request.request_id), h).child(head);
            shell.max_h(h).child(body).child(foot.flex_shrink_0()).into_any_element()
        }
        None => shell.child(head).child(foot).into_any_element(),
    }
}
