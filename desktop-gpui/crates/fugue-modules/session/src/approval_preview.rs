//! The preview of an approval card (FUG-416): the host's escaped text in monospace, left to right, drawn in full (the host
//! keeps it under 8 KiB), and the full input behind "Show full" in a box that scrolls with a visible scrollbar. When the host
//! offers no full input but the preview leaves something out, a muted line says so.
//!
//! The strings arrive already forced left to right (`fugue_store::ApprovalCard`); ligatures are off, so `->` or `!=` in a
//! command is drawn as typed.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, Entity, FontFeatures, IntoElement, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use fugue_store::{ApprovalEntry, ApprovalsStore};
use ui_kit::px;
use ui_kit::{button, scroll_y, ButtonKind, ControlSize, Tokens, RADIUS_ROW, TEXT_SM};

/// The warning under a preview whose input held characters the host escaped. The host sets the flag; this is its sentence.
pub const HIDDEN_CHARACTERS: &str = "This input contains hidden characters. They are shown as \\u{...} escapes.";

/// The warning when the host escaped right-to-left letters of the input.
pub const RTL_CHARACTERS: &str = "This input contains right-to-left text. It is shown as \\u{...} escapes.";

/// The warning when the host detected mixed-script homoglyphs, combining overlay marks, or strong right-to-left letters.
pub const MIXED_SCRIPT: &str = "This input mixes scripts or uses overlay marks that can disguise text.";

/// The tallest the preview or the full input may be before it scrolls.
const FULL_MAX_H: f32 = 320.0;

/// The look of a code box: monospace without ligatures, a soft fill.
fn code_box(cx: &App) -> Div {
    let t = Tokens::of(cx);
    div()
        .w_full()
        .min_w_0()
        .px_2()
        .py_2()
        .rounded(px(RADIUS_ROW))
        .bg(t.fill_soft)
        .font_family(cx.theme().mono_font_family.clone())
        .font_features(FontFeatures::disable_ligatures())
        .text_size(px(TEXT_SM))
        .text_color(t.fg)
}

fn muted(cx: &App, text: String) -> Div {
    div().text_size(px(TEXT_SM)).text_color(Tokens::of(cx).fg_muted).child(text)
}

/// What the preview leaves out and the card cannot show either, driven only by the host's flags: the fields it hides and the
/// cut it made, both when both apply.
fn not_shown(entry: &ApprovalEntry) -> Option<String> {
    let p = &entry.request.card.preview;
    if p.full.is_some() {
        return None;
    }
    let mut parts = Vec::new();
    match p.hidden_field_count {
        0 => {}
        1 => parts.push("+1 field not shown".to_owned()),
        n => parts.push(format!("+{n} fields not shown")),
    }
    if p.text_truncated {
        parts.push("Input cut; not all of it is shown".to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(". "))
}

/// The preview, and "Show full" with what it opens, when the host gave a full input. With `fit` (a card with a height cap,
/// FUG-420) the preview is a bounded scroll box too, like the full input, so neither grows past `FULL_MAX_H` in a card whose
/// body scrolls; without it the preview is drawn whole, as the Inbox draws it.
pub fn preview(entry: &ApprovalEntry, store: Option<&Entity<ApprovalsStore>>, fit: bool, cx: &App) -> Option<AnyElement> {
    let request_id = &entry.request.request_id;
    let p = &entry.request.card.preview;
    let mut col = v_flex().w_full().gap_2();
    let mut any = false;
    if !p.text.is_empty() {
        col = col.child(if fit {
            let area = scroll_y(format!("approval-text-{request_id}"), px(FULL_MAX_H)).child(SharedString::from(p.text.clone()));
            code_box(cx).p_0().child(area.px_2().py_2())
        } else {
            code_box(cx).child(SharedString::from(p.text.clone()))
        });
        any = true;
    }
    if let Some(full) = &p.full {
        let label = match (entry.expanded, p.hidden_field_count) {
            (true, _) => "Show less".to_owned(),
            (false, 0) => "Show full".to_owned(),
            (false, 1) => "Show full (+1 field)".to_owned(),
            (false, n) => format!("Show full (+{n} fields)"),
        };
        let toggle = button(format!("approval-full-{request_id}"), label, ButtonKind::Ghost, ControlSize::Compact);
        let toggle = match store {
            Some(store) => {
                let (store, id) = (store.clone(), request_id.clone());
                toggle.on_click(move |_, _, cx| store.update(cx, |s, cx| s.toggle_full(&id, cx)))
            }
            None => toggle.tab_stop(false),
        };
        col = col.child(h_flex().child(toggle));
        if entry.expanded {
            let area = scroll_y(format!("approval-full-text-{request_id}"), px(FULL_MAX_H)).child(SharedString::from(full.clone()));
            col = col.child(code_box(cx).p_0().child(area.px_2().py_2()));
            if p.full_truncated {
                col = col.child(muted(cx, "Full input cut; not all of it is shown".to_owned()));
            }
        }
        any = true;
    }
    if let Some(note) = not_shown(entry) {
        col = col.child(muted(cx, note));
        any = true;
    }
    any.then(|| col.into_any_element())
}
