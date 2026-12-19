//! The preview of an approval card (FUG-416): the host's escaped text in monospace, left to right, drawn in full (the host
//! keeps it under 8 KiB), and the full input behind "Show full" in a box that scrolls with a visible scrollbar. When the host
//! offers no full input but the preview leaves something out, a muted line says so.
//!
//! The strings arrive already forced left to right (`fugue_store::ApprovalCard`); ligatures are off, so `->` or `!=` in a
//! command is drawn as typed.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Div, Entity, FontFeatures, IntoElement, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use fugue_kit::{button, scroll_y, ButtonKind, ControlSize, Tokens, RADIUS_ROW, TEXT_SM};
use fugue_store::{ApprovalEntry, ApprovalsStore};

/// The warning under a preview whose input held characters the host escaped. The host sets the flag; this is its sentence.
pub const HIDDEN_CHARACTERS: &str = "This input contains hidden characters. They are shown as \\u{...} escapes.";

/// The warning when the host escaped right-to-left letters of the input.
pub const RTL_CHARACTERS: &str = "This input contains right-to-left text. It is shown as \\u{...} escapes.";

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

/// A code box whose text scrolls past `FULL_MAX_H` and gives up height when the card around it has a cap: the scroll area is the
/// box's only child and the box is the column's, so each lets go of its height in turn (FUG-420).
fn scrolled(id: String, text: &str, cx: &App) -> Div {
    let area = scroll_y(id, px(FULL_MAX_H)).child(SharedString::from(text.to_owned())).px_2().py_2();
    code_box(cx).p_0().flex().flex_col().flex_shrink(1.0).min_h_0().child(area)
}

/// The preview, and "Show full" with what it opens, when the host gave a full input. With `fit` the preview may shrink inside a
/// card that has a height cap (FUG-420): the full input then gives way, so the rest of the card stays in view; without it the
/// full input is as tall as `FULL_MAX_H` allows.
pub fn preview(entry: &ApprovalEntry, store: &Entity<ApprovalsStore>, fit: bool, cx: &App) -> Option<AnyElement> {
    let request_id = &entry.request.request_id;
    let p = &entry.request.card.preview;
    let mut col = v_flex().w_full().gap_2();
    if fit {
        col = col.flex_shrink(1.0).min_h_0();
    }
    let mut any = false;
    if !p.text.is_empty() {
        // With the full input open, that is the part that gives way and the preview stays whole.
        let full_open = entry.expanded && p.full.is_some();
        col = col.child(if fit && !full_open {
            scrolled(format!("approval-text-{request_id}"), &p.text, cx)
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
        let (store, id) = (store.clone(), request_id.clone());
        let toggle = button(format!("approval-full-{request_id}"), label, ButtonKind::Ghost, ControlSize::Compact)
            .on_click(move |_, _, cx| store.update(cx, |s, cx| s.toggle_full(&id, cx)));
        col = col.child(h_flex().child(toggle));
        if entry.expanded {
            col = col.child(scrolled(format!("approval-full-text-{request_id}"), full, cx));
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
