//! Task controls and waiting-row action buttons for running/waiting transcript rows (FUG-556).
//!
//! All button labels come verbatim from the host (`ComposerSession` / `TranscriptRowSpec`).
//! Controls sit outside the collapsible trigger so clicking them never toggles the row.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, FontWeight, SharedString};
use gpui_component::h_flex;

use fugue_store::TranscriptRowSpec;
use ui_kit::{pressable, Tokens, RADIUS_SM, TEXT_CAPTION};

use crate::trow::Ctx;
use ui_kit::px;

/// Minimum height for inline compact action buttons (Apple HIG >= 20pt hit target).
const ACTION_MIN_H: f32 = 22.0;

/// Renders a compact inline action button using `ui_kit::pressable` (Tab focus ring, Enter/Space).
/// When `disabled` is true, it renders muted with no click handler or tab stop.
pub fn action_button(
    id: ElementId,
    label: String,
    disabled: bool,
    warning_tone: bool,
    on_press: impl Fn(&mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = Tokens::of(cx);
    let (bg, fg, border) = if warning_tone {
        (t.tone_warning.bg, t.tone_warning.fg, t.tone_warning.fg.opacity(0.35))
    } else {
        (t.canvas_bg, if disabled { t.fg_subtle } else { t.fg_muted }, t.border_subtle)
    };
    let base = div()
        .id(id)
        .flex_shrink_0()
        .min_h(px(ACTION_MIN_H))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .aria_label(SharedString::from(label.clone()))
        .child(SharedString::from(label));
    if disabled {
        return base.opacity(0.6).into_any_element();
    }
    pressable(base, on_press, cx).into_any_element()
}

/// Renders the trailing waiting-row action button (`spec.warning && !spec.action.is_empty()`),
/// or the host's task control buttons (`Background` / `Stop`) when capability and row flags allow.
pub fn row_controls(spec: &TranscriptRowSpec, item_id: &str, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    if spec.warning && !spec.action.is_empty() {
        let id = ElementId::from(SharedString::from(format!("row-action:{item_id}")));
        let on_open = ctx.open_inbox(item_id);
        return Some(action_button(id, spec.action.clone(), false, true, on_open, cx));
    }
    if !spec.running || ctx.state.locked() {
        return None;
    }
    let config = ctx.state.task_controls();
    if !config.enabled {
        return None;
    }
    let mut buttons: Vec<AnyElement> = Vec::new();
    if spec.can_background && !config.background_label.is_empty() {
        let id = ElementId::from(SharedString::from(format!("task-bg:{item_id}")));
        let disabled = ctx.state.background_pending();
        let on_bg = ctx.background_task(item_id);
        buttons.push(action_button(id, config.background_label.clone(), disabled, false, on_bg, cx));
    }
    if spec.can_stop && !spec.task_id.is_empty() && !config.stop_label.is_empty() {
        let id = ElementId::from(SharedString::from(format!("task-stop:{item_id}")));
        let disabled = ctx.state.stop_pending();
        let on_stop = ctx.stop_task(&spec.task_id);
        buttons.push(action_button(id, config.stop_label.clone(), disabled, false, on_stop, cx));
    }
    if buttons.is_empty() {
        return None;
    }
    Some(h_flex().flex_shrink_0().gap_1().items_center().children(buttons).into_any_element())
}
