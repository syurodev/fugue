//! A GitHub alert drawn as a callout (FUG-559): an icon and the marker's word in the alert's tone over a soft wash of it,
//! then the body as Markdown. The tone is never the only cue: the icon and the word say the kind too. There is no coloured
//! edge, only the wash.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use crate::alerts::Kind;
use crate::links;
use fugue_store::TranscriptRowSpec;
use ui_kit::px;
use ui_kit::{lucide, Tokens, ICON_SM, RADIUS_SM, TEXT_SM};

fn icon(kind: Kind) -> Lucide {
    match kind {
        Kind::Note => Lucide::Info,
        Kind::Tip => Lucide::Lightbulb,
        Kind::Important => Lucide::MessageSquareWarning,
        Kind::Warning => Lucide::TriangleAlert,
        Kind::Caution => Lucide::OctagonAlert,
    }
}

pub fn callout(
    id: ElementId,
    kind: Kind,
    title: SharedString,
    body: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
    cx: &App,
) -> AnyElement {
    let t = Tokens::of(cx);
    // Important has no tone of its own in the Kit: it takes the neutral one, and its icon tells it from a note.
    let tone = match kind {
        Kind::Note => t.tone_info,
        Kind::Tip => t.tone_success,
        Kind::Important => t.tone_neutral,
        Kind::Warning => t.tone_warning,
        Kind::Caution => t.tone_danger,
    };
    let head = h_flex()
        .gap_2()
        .items_center()
        .text_color(tone.fg)
        .child(lucide(icon(kind), ICON_SM, cx).text_color(tone.fg))
        .child(div().text_size(px(TEXT_SM)).font_weight(gpui::FontWeight::MEDIUM).child(title));
    let body = (!body.trim().is_empty()).then(|| div().w_full().min_w_0().text_color(t.fg).child(links::markdown(id, body, spec)));
    v_flex().w_full().gap_1().px_3().py_2().rounded(px(RADIUS_SM)).bg(tone.bg).child(head).children(body).into_any_element()
}
