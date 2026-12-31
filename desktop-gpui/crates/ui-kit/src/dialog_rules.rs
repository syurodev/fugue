//! The pure rules of the dialog shell (FUG-450): the name to type, and when the dialog may submit or close.
//!
//! The name to type. What is shown is what has to be typed: every character that could hide or reorder text (controls,
//! bidi marks and overrides, zero-width and other invisible characters, any space but U+0020) is written out as
//! `\u{XXXX}`, and the typed text is compared with that written form. So a hostile name cannot look like another one,
//! and the confirmation stays possible. The match is exact, code point by code point, after outer white space is
//! trimmed from both sides: composed and decomposed Unicode are NOT the same (the shown name is selectable, so it can
//! be copied when the keyboard would spell it the other way).

/// Whether a character would not be seen as itself where it stands.
pub fn hidden(c: char) -> bool {
    c != ' '
        && (c.is_control()
            || c.is_whitespace()
            || matches!(c, '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
                | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
                | '\u{2800}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}'
                | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}'))
}

/// Whether a character can change what a paste does or the order a line is read in: the narrow rule, for a file's
/// name, where emoji joiners and the odd kinds of space are ordinary (a macOS screenshot has one).
pub fn reorders(c: char) -> bool {
    c.is_control() || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// `name` as it is shown and as it has to be typed.
pub fn shown_name(name: &str) -> String {
    write_out(name, hidden)
}

/// A file's name as it is shown: only what `reorders` is written out.
pub fn shown_file_name(name: &str) -> String {
    write_out(name, reorders)
}

fn write_out(name: &str, out_of_sight: fn(char) -> bool) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if out_of_sight(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether `typed` confirms `name`. A name that shows as nothing is never confirmed.
pub(crate) fn name_matches(typed: &str, name: &str) -> bool {
    let shown = shown_name(name);
    let want = shown.trim();
    !want.is_empty() && typed.trim() == want
}

/// What stands between the dialog and a submit.
#[derive(Clone, Copy, Default)]
pub(crate) struct Gate {
    pub busy: bool,
    pub dismissed: bool,
    /// An input method is still composing in one of the dialog's fields.
    pub composing: bool,
    /// The name matches (where one is asked for) and the form says it is ready.
    pub ready: bool,
}

impl Gate {
    pub(crate) fn may_submit(self) -> bool {
        !self.busy && !self.dismissed && !self.composing && self.ready
    }
}

/// Whether Enter outside a button submits: never for a destructive action.
pub(crate) fn enter_submits(destructive: bool) -> bool {
    !destructive
}

/// Whether a click on the dimmed window closes the dialog: not while busy, and never over typed or changed text.
pub(crate) fn backdrop_closes(busy: bool, changed: bool) -> bool {
    !busy && !changed
}

#[cfg(test)]
#[path = "dialog_rules_tests.rs"]
mod tests;
