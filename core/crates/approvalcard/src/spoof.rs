//! Text that reads as something else: a token that mixes scripts, an overlay mark, or
//! right-to-left letters. The port of `approval_card_script.go`.

use unicode_script::Script;

use crate::preview::display_input;
use crate::unicode::{is_combining_overlay, is_rtl, is_token_char, letter_script};
use crate::view::{View, ViewOption};

pub(crate) fn is_spoofed(text: &str) -> bool {
    let mut script = None;
    for c in text.chars() {
        let next = if c.is_ascii_alphabetic() {
            Script::Latin
        } else if c.is_ascii() {
            if !(c.is_ascii_digit() || c == '_' || c == '-') {
                script = None;
            }
            continue;
        } else if is_rtl(c) || is_combining_overlay(c) {
            return true;
        } else if !is_token_char(c) {
            script = None;
            continue;
        } else {
            let Some(letter) = letter_script(c) else { continue };
            letter
        };
        if script.is_some_and(|current| current != next) {
            return true;
        }
        script = Some(next);
    }
    false
}

/// Whether any untrusted text of the request is one.
pub(crate) fn view_is_spoofed(view: &View) -> bool {
    let option = |o: &ViewOption| is_spoofed(&o.label) || is_spoofed(&o.description);
    let shown = || display_input(&view.detail).found.is_some_and(|(_, value)| is_spoofed(&value));
    [&view.tool, &view.summary, &view.body].into_iter().any(|text| is_spoofed(text))
        || (!view.detail.trim().is_empty() && (is_spoofed(&view.detail) || shown()))
        || view.options.iter().any(option)
        || view.questions.iter().any(|q| is_spoofed(&q.header) || is_spoofed(&q.prompt) || q.options.iter().any(option))
}
