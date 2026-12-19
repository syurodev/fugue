//! The preview of an approval card (FUG-416): the host's escaped text in monospace, left to right, never clipped without "Show
//! full", and the full input behind that button. Both boxes scroll inside their own height, so nothing of either is cut off.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Entity, IntoElement, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use fugue_kit::{button, ButtonKind, ControlSize, Tokens, RADIUS_ROW, TEXT_SM};
use fugue_store::{ApprovalEntry, ApprovalsStore};

/// The warning under a preview whose input held characters the host escaped. The host sets the flag; this is its sentence.
pub const HIDDEN_CHARACTERS: &str = "This input contains hidden characters. They are shown as \\u{...} escapes.";

/// The tallest a preview may be before it scrolls.
const PREVIEW_MAX_H: f32 = 160.0;
/// The tallest the full input may be before it scrolls.
const FULL_MAX_H: f32 = 320.0;

fn mono_box(id: SharedString, text: &str, truncated: bool, max_h: f32, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let ellipsis = if truncated { "\u{2026}" } else { "" };
    div()
        .id(id)
        .w_full()
        .max_h(px(max_h))
        .overflow_y_scroll()
        .px_2()
        .py_2()
        .rounded(px(RADIUS_ROW))
        .bg(t.fill_soft)
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(TEXT_SM))
        .text_color(t.fg)
        .child(format!("{text}{ellipsis}"))
        .into_any_element()
}

/// The preview, and "Show full" with what it opens, when the host gave a full input.
pub fn preview(entry: &ApprovalEntry, store: &Entity<ApprovalsStore>, cx: &App) -> Option<AnyElement> {
    let request_id = &entry.request.request_id;
    let p = &entry.request.card.preview;
    let mut col = v_flex().w_full().gap_2();
    let mut any = false;
    if !p.text.is_empty() {
        col = col.child(mono_box(format!("approval-preview-{request_id}").into(), &p.text, p.text_truncated, PREVIEW_MAX_H, cx));
        any = true;
    }
    if let Some(full) = &p.full {
        let label = match (entry.expanded, p.hidden_field_count) {
            (true, _) => "Show less".to_owned(),
            (false, 0) => "Show full".to_owned(),
            (false, 1) => "Show full (+1 field)".to_owned(),
            (false, n) => format!("Show full (+{n} fields)"),
        };
        let (store, id) = (store.clone(), request_id.clone());
        let toggle = button(format!("approval-full-{request_id}"), label, ButtonKind::Ghost, ControlSize::Compact)
            .on_click(move |_, _, cx| store.update(cx, |s, cx| s.toggle_full(&id, cx)));
        col = col.child(h_flex().child(toggle));
        if entry.expanded {
            col = col.child(mono_box(format!("approval-full-text-{request_id}").into(), full, p.full_truncated, FULL_MAX_H, cx));
        }
        any = true;
    }
    any.then(|| col.into_any_element())
}
