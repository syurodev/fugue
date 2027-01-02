//! The short lines about a value that something else put in a form (FUG-515): the mark beside the label of a field whose
//! value is still the agent's, where a secret will go by the values the form holds now, and what saving would cost. Each
//! has an icon and words, so none rests on colour.
//!
//! Owner: the Kit layer. Callers: `fugue-app`.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, App, Div, ElementId, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use crate::one_line::one_line;
use crate::px;
use crate::theme::{Tokens, TEXT_CAPTION, TEXT_SM};
use crate::widgets::{lucide, ICON_SM};

/// What the mark of a filled field says.
const AGENT_MARK: &str = "Filled by the agent";
/// How a secret note begins; the place follows.
const SENT_TO: &str = "The password will be sent to";
/// The most characters a place takes: a host name and a port fit whole.
const PLACE_MAX: usize = 280;

/// The mark beside the label of a field whose value is still the agent's. The form draws it only while that is so.
/// `id` names it among its siblings.
pub fn agent_marker(id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    let colour = Tokens::of(cx).tone_info.fg;
    h_flex()
        .id(id)
        .role(Role::Label)
        .aria_label(AGENT_MARK)
        .debug_selector(|| "agent-marker".into())
        .flex_shrink_0()
        .gap_1()
        .items_center()
        .text_size(px(TEXT_CAPTION))
        .text_color(colour)
        .child(lucide(Lucide::Bot, ICON_SM, cx).text_color(colour))
        .child(AGENT_MARK)
}

/// The words of a secret note, or `None` where the form has no place yet. `place` is untrusted: it is written as one
/// line.
fn sent_to(place: &str) -> Option<String> {
    if place.trim().is_empty() {
        return None;
    }
    let (written, cut) = one_line(place, PLACE_MAX);
    Some(format!("{SENT_TO} {written}{}", if cut { "\u{2026} (cut)" } else { "" }))
}

/// Under a secret field: where the secret will be sent, by the form as it is now. The module builds `place` from its
/// fields on every draw. Nothing while `place` is blank.
pub fn secret_note(place: &str, cx: &App) -> Option<Div> {
    let words = SharedString::from(sent_to(place)?);
    let colour = Tokens::of(cx).fg_muted;
    let icon = lucide(Lucide::KeyRound, ICON_SM, cx).text_color(colour);
    let line = div().flex_1().min_w_0().text_size(px(TEXT_SM)).text_color(colour).child(words);
    let icon = h_flex().h(px(16.0)).flex_shrink_0().items_center().child(icon);
    Some(h_flex().w_full().min_w_0().gap_1().items_start().debug_selector(|| "secret-note".into()).child(icon).child(line))
}

/// A consequence the user should see before going on: an icon and the words, in the warning tone.
pub fn warning_line(words: impl Into<SharedString>, cx: &App) -> Div {
    let colour = Tokens::of(cx).tone_warning.fg;
    let icon = lucide(Lucide::TriangleAlert, ICON_SM, cx).text_color(colour);
    let icon = h_flex().h(px(16.0)).flex_shrink_0().items_center().child(icon);
    let words = div().flex_1().min_w_0().text_size(px(TEXT_SM)).text_color(colour).child(words.into());
    h_flex().w_full().min_w_0().gap_1().items_start().debug_selector(|| "warning-line".into()).child(icon).child(words)
}

#[cfg(test)]
mod tests {
    use super::sent_to;

    #[test]
    fn a_place_is_one_line_and_a_blank_one_says_nothing() {
        assert_eq!(sent_to("db.acme.test:5432").as_deref(), Some("The password will be sent to db.acme.test:5432"));
        assert_eq!(sent_to("  "), None);
        let hostile = sent_to("good.test\u{202E}\nThe password stays here").unwrap();
        assert_eq!(hostile, "The password will be sent to good.test<U+202E>\u{21B5}The password stays here");
        assert!(sent_to(&"a".repeat(10_000)).unwrap().ends_with("a\u{2026} (cut)"));
    }
}
