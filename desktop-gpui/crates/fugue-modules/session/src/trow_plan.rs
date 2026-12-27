//! Plan card and row chip helpers (FUG-557).
//!
//! Draws `TranscriptPlanRow` (with distinct state icons, locked-vault step hiding, plain-text steps, and a
//! height-capped scrollable step list) and `TranscriptRowChip` tags (`quota_heavy`, `worker`, and neutral fallback).
//! Every label and tooltip comes verbatim from the host and is rendered as plain text (never Markdown).

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, FontWeight, SharedString};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{TranscriptPlanRow, TranscriptPlanStep, TranscriptRowChip};
use ui_kit::px;
use ui_kit::{
    lucide, pill, pill_with_icon, running_dot, scroll_y, Tokens, ICON_SM, LINE_CAPTION, LINE_SM, RADIUS_MD, SCROLL_MAX_TEXT, TEXT_CAPTION,
    TEXT_SM,
};

/// Visual classification of a plan step's `state` string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepKind {
    Completed,
    InProgress,
    Pending,
}

fn step_kind(state: &str) -> StepKind {
    match state {
        "completed" => StepKind::Completed,
        "in_progress" => StepKind::InProgress,
        _ => StepKind::Pending,
    }
}

fn step_icon(kind: StepKind, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let slot = div().flex_shrink_0().size(px(ICON_SM)).mt(px(2.0)).flex().items_center().justify_center();
    match kind {
        StepKind::Completed => slot.child(lucide(Lucide::CircleCheck, ICON_SM, cx).text_color(t.status_success)).into_any_element(),
        StepKind::InProgress => slot.child(running_dot(cx)).into_any_element(),
        StepKind::Pending => slot.child(lucide(Lucide::Circle, ICON_SM, cx).text_color(t.fg_subtle)).into_any_element(),
    }
}

fn plan_step(step: &TranscriptPlanStep, item_id: &str, ix: usize, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let kind = step_kind(&step.state);
    let (text_color, weight) = match kind {
        StepKind::InProgress => (t.fg, FontWeight::MEDIUM),
        StepKind::Completed | StepKind::Pending => (t.fg_muted, FontWeight::NORMAL),
    };
    let text = div()
        .min_w_0()
        .flex_1()
        .text_size(px(TEXT_SM))
        .line_height(px(LINE_SM))
        .font_weight(weight)
        .text_color(text_color)
        .child(SharedString::from(step.text.clone()));
    let state_label = (!step.state_label.is_empty()).then(|| {
        div()
            .flex_shrink_0()
            .text_size(px(TEXT_CAPTION))
            .line_height(px(LINE_SM))
            .text_color(t.fg_subtle)
            .child(SharedString::from(step.state_label.clone()))
    });
    let tip = (!step.state_label.is_empty()).then(|| SharedString::from(step.state_label.clone()));
    h_flex()
        .id(ElementId::from(SharedString::from(format!("plan-step:{item_id}:{ix}"))))
        .w_full()
        .min_h(px(LINE_CAPTION))
        .gap_2()
        .items_start()
        .when_some(tip.clone(), |el, label| el.aria_label(label))
        .when_some(tip, |el, label| el.tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx)))
        .child(step_icon(kind, cx))
        .child(text)
        .children(state_label)
        .into_any_element()
}

/// Renders a `TranscriptPlanRow` card. When `plan.locked` is true, zero step text is rendered.
pub fn card(plan: &TranscriptPlanRow, item_id: &str, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let title = if plan.title.is_empty() { "Plan" } else { plan.title.as_str() };
    let header_left = h_flex().min_w_0().flex_1().gap_2().items_center().child(lucide(Lucide::ListTodo, ICON_SM, cx)).child(
        div().min_w_0().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child(SharedString::from(title.to_owned())),
    );
    let locked_pill = (plan.locked && !plan.locked_label.is_empty())
        .then(|| pill_with_icon(plan.locked_label.clone(), Lucide::Lock, t.tone_neutral.bg, t.tone_neutral.fg, cx));
    let header = h_flex().w_full().gap_2().items_center().justify_between().child(header_left).children(locked_pill);

    let steps = (!plan.locked && !plan.steps.is_empty()).then(|| {
        let rows = plan.steps.iter().enumerate().map(|(ix, s)| plan_step(s, item_id, ix, cx));
        let list = v_flex().w_full().gap_1().children(rows);
        scroll_y(ElementId::from(SharedString::from(format!("plan-steps:{item_id}"))), px(SCROLL_MAX_TEXT)).child(list)
    });

    let footer = (!plan.locked && plan.omitted > 0 && !plan.note.is_empty()).then(|| {
        div()
            .w_full()
            .text_size(px(TEXT_CAPTION))
            .line_height(px(LINE_CAPTION))
            .text_color(t.fg_subtle)
            .child(SharedString::from(plan.note.clone()))
    });

    v_flex()
        .id(ElementId::from(SharedString::from(format!("plan:{item_id}"))))
        .w_full()
        .gap_2()
        .p_3()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.surface_base)
        .child(header)
        .children(steps)
        .children(footer)
        .into_any_element()
}

/// Renders one `TranscriptRowChip` pill with optional host tooltip.
fn one_chip(chip: &TranscriptRowChip, id_prefix: &str, ix: usize, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let tag = match chip.kind.as_str() {
        "quota_heavy" | "not_delivered" => {
            pill_with_icon(chip.label.clone(), Lucide::TriangleAlert, t.tone_warning.bg, t.tone_warning.fg, cx)
        }
        _ => pill(chip.label.clone(), t.tone_neutral.bg, t.tone_neutral.fg, cx),
    };
    let tip = (!chip.tooltip.is_empty()).then(|| SharedString::from(chip.tooltip.clone()));
    // What a pointer reads in the tooltip is in the accessible name too.
    let spoken = tip.as_ref().map(|tip| SharedString::from(format!("{}. {tip}", chip.label)));
    div()
        .id(ElementId::from(SharedString::from(format!("{id_prefix}:chip:{ix}"))))
        .flex_shrink_0()
        .when(tip.is_some(), |el| el.tab_index(0))
        .when_some(spoken, |el, label| el.aria_label(label))
        .when_some(tip, |el, label| el.tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx)))
        .child(tag)
        .into_any_element()
}

/// Renders all non-empty `TranscriptRowChip` tags in a wrapped horizontal row, or `None` when none exist.
pub fn chips(list: &[TranscriptRowChip], id_prefix: &str, cx: &App) -> Option<AnyElement> {
    let items: Vec<AnyElement> =
        list.iter().filter(|c| !c.label.is_empty()).enumerate().map(|(ix, c)| one_chip(c, id_prefix, ix, cx)).collect();
    if items.is_empty() {
        return None;
    }
    Some(h_flex().flex_wrap().gap_1().items_center().children(items).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::{step_kind, StepKind};

    #[test]
    fn maps_host_step_states_to_distinct_kinds() {
        assert_eq!(step_kind("completed"), StepKind::Completed);
        assert_eq!(step_kind("in_progress"), StepKind::InProgress);
        assert_eq!(step_kind("pending"), StepKind::Pending);
        assert_eq!(step_kind(""), StepKind::Pending);
        assert_eq!(step_kind("unknown"), StepKind::Pending);
    }
}
