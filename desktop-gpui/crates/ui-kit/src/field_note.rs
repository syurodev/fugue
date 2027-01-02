//! The short lines about a value that something else put in a form (FUG-515): the mark beside the label of a field whose
//! value is still the agent's, where a secret will go by the values the form holds now, and what saving would cost. Each
//! says it in words, so none rests on colour, and is read out by a screen reader.
//!
//! Owner: the Kit layer. Callers: `fugue-app`.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, App, Div, ElementId, Hsla, SharedString, Stateful};
use gpui_component::h_flex;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;

use crate::one_line::one_line;
use crate::px;
use crate::theme::{Tokens, TEXT_SM};
use crate::widgets::{lucide, ICON_SM};

/// What the mark of a filled field says.
const AGENT_MARK: &str = "Filled by the agent";
/// The most characters a place takes: a host name and a port fit whole.
const PLACE_MAX: usize = 280;

/// The mark beside the label of a field whose value is still the agent's: the agent's icon, with the words as its
/// tooltip and for a screen reader, since the banner over the form says them once. The form draws it only while that is
/// so. `id` names it among its siblings.
pub fn agent_marker(id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    let colour = Tokens::of(cx).tone_info.fg;
    h_flex()
        .id(id)
        .role(Role::Label)
        .aria_label(AGENT_MARK)
        .debug_selector(|| "agent-marker".into())
        .flex_shrink_0()
        .items_center()
        .tooltip(|window, cx| Tooltip::new(AGENT_MARK).build(window, cx))
        .child(lucide(Lucide::Bot, ICON_SM, cx).text_color(colour))
}

/// The words of a secret note, or `None` where the form has no place yet. `name` is the module's word for the secret
/// (password, passphrase, token); `place` is untrusted: it is written as one line.
fn sent_to(name: &str, place: &str) -> Option<String> {
    if place.trim().is_empty() {
        return None;
    }
    let (written, cut) = one_line(place, PLACE_MAX);
    Some(format!("The {name} will be sent to {written}{}", if cut { "\u{2026} (cut)" } else { "" }))
}

fn line(id: ElementId, words: SharedString, icon: Lucide, colour: Hsla, cx: &App) -> Stateful<Div> {
    let icon = lucide(icon, ICON_SM, cx).text_color(colour);
    let icon = h_flex().h(px(16.0)).flex_shrink_0().items_center().child(icon);
    let text = div().flex_1().min_w_0().text_size(px(TEXT_SM)).text_color(colour).child(words.clone());
    h_flex().id(id).role(Role::Label).aria_label(words).w_full().min_w_0().gap_1().items_start().child(icon).child(text)
}

/// Under a secret field: where the secret will be sent, by the form as it is now. The module builds `place` from its
/// fields on every draw. Nothing while `place` is blank. `id` names it among its siblings.
pub fn secret_note(id: impl Into<ElementId>, name: &str, place: &str, cx: &App) -> Option<Stateful<Div>> {
    let words = SharedString::from(sent_to(name, place)?);
    let colour = Tokens::of(cx).fg_muted;
    Some(line(id.into(), words, Lucide::KeyRound, colour, cx).debug_selector(|| "secret-note".into()))
}

/// A consequence the user should see before going on, said in a block under its words, which a question and the banner
/// of a filled form both are: words alone, in the colour of the text, which carry it. `id` names it among its siblings.
pub fn warning_line(id: impl Into<ElementId>, words: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let (id, words, colour): (ElementId, SharedString, _) = (id.into(), words.into(), Tokens::of(cx).fg);
    let line = div().id(id).role(Role::Label).aria_label(words.clone()).w_full().min_w_0();
    line.text_size(px(TEXT_SM)).text_color(colour).debug_selector(|| "warning-line".into()).child(words)
}

#[cfg(test)]
mod tests {
    use super::sent_to;

    #[test]
    fn a_place_is_one_line_and_a_blank_one_says_nothing() {
        assert_eq!(sent_to("password", "db.acme.test:5432").as_deref(), Some("The password will be sent to db.acme.test:5432"));
        assert_eq!(sent_to("token", "api.test").as_deref(), Some("The token will be sent to api.test"));
        assert_eq!(sent_to("password", "  "), None);
        let hostile = sent_to("password", "good.test\u{202E}\nThe password stays here").unwrap();
        assert_eq!(hostile, "The password will be sent to good.test<U+202E>\u{21B5}The password stays here");
        assert!(sent_to("password", &"a".repeat(10_000)).unwrap().ends_with("a\u{2026} (cut)"));
    }
}
