//! Text that reads as something else: a token that mixes scripts, an overlay mark, or
//! right-to-left letters. The port of `approval_card_script.go`.

use unicode_script::Script;

use crate::json::{tokens, Token};
use crate::unicode::{is_ascii_double, is_combining_overlay, is_rtl, is_token_char, letter_script, looks_latin};
use crate::view::{View, ViewOption};

/// The word is at least two letters, each a Cyrillic or Greek one that reads as a Latin one.
fn wholly_lookalike(word: &str) -> bool {
    let mut letters = word.chars().filter(|c| c.is_alphabetic()).peekable();
    letters.peek().is_some() && letters.clone().all(looks_latin) && letters.count() > 1
}

/// A word written wholly in Cyrillic or Greek letters that read as Latin ones: as the first word
/// of a line, where a program stands, or anywhere in a text that has no other letter of those
/// scripts, which Russian or Greek prose has.
fn imitates_latin(text: &str) -> bool {
    let foreign = |c: char| !c.is_ascii() && matches!(letter_script(c), Some(Script::Cyrillic | Script::Greek));
    if text.is_ascii() {
        return false;
    }
    let latin = text.chars().any(|c| c.is_ascii_alphabetic());
    let first = |line: &str| line.split_whitespace().next().is_some_and(wholly_lookalike);
    if latin && text.lines().any(first) {
        return true;
    }
    if text.chars().any(|c| foreign(c) && !looks_latin(c)) {
        return false;
    }
    text.split(|c: char| !is_token_char(c)).any(|word| {
        let mut letters = word.chars().filter(|c| c.is_alphabetic()).peekable();
        letters.peek().is_some() && letters.clone().all(looks_latin) && (latin || letters.count() > 1)
    })
}

pub(crate) fn is_spoofed(text: &str) -> bool {
    if text.chars().any(is_ascii_double) || imitates_latin(text) {
        return true;
    }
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
    // Every key and string as decoded: the full input may show any of them.
    let decoded = || {
        let written = |token: &Token| matches!(token, Token::Key(text) | Token::Text(text) if is_spoofed(text));
        tokens(&view.detail).is_some_and(|tokens| tokens.iter().any(written))
    };
    [&view.tool, &view.summary, &view.body, &view.grant_scope_label, &view.env_tag].into_iter().any(|text| is_spoofed(text))
        || (!view.detail.trim().is_empty() && (is_spoofed(&view.detail) || decoded()))
        || view.options.iter().any(option)
        || view.questions.iter().any(|q| is_spoofed(&q.header) || is_spoofed(&q.prompt) || q.options.iter().any(option))
}
