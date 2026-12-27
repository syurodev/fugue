//! Text of GitHub or of a tracker as it leaves the host: the protected values masked, and no
//! control or direction character that could make a client show something else than it holds.
//! The store keeps what was read; this is applied to every answer and event that carries it.
//!
//! Callers: `wire` and `topic`.

use fugue_transcript::Redactor;
use fugue_urlpolicy::is_invisible_rune;

/// What joins and styles an emoji is kept: it moves no text.
fn hidden(c: char) -> bool {
    is_invisible_rune(c) && !matches!(c, '\u{200d}' | '\u{fe00}'..='\u{fe0f}')
}

fn clean(text: &str, lines: bool) -> String {
    let kept = text.chars().filter(|c| !hidden(*c));
    kept.map(|c| if c.is_control() && !(lines && matches!(c, '\n' | '\t')) { ' ' } else { c }).collect()
}

/// `text` as a client may see it. With `lines`, line breaks and tabs stay.
pub(super) fn shown<R: Redactor + ?Sized>(text: &str, mask: &R, lines: bool) -> String {
    // Masked as it is, then again: a character taken out may have split a protected value.
    let cleaned = clean(&mask.redact(text), lines);
    mask.redact(&cleaned).into_owned()
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    struct Hide;

    impl Redactor for Hide {
        fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
            match text.contains("plum-seven") {
                true => Cow::Owned(text.replace("plum-seven", "[x]")),
                false => Cow::Borrowed(text),
            }
        }
    }

    #[test]
    fn controls_direction_marks_and_protected_values_do_not_leave() {
        let raw = "fix \u{202e}gnp.exe\u{2066}\u{0007}\r\n\u{1b}[31m plum-\u{200b}seven plum-seven \u{2764}\u{fe0f}";
        assert_eq!(shown(raw, &Hide, false), "fix gnp.exe    [31m [x] [x] \u{2764}\u{fe0f}");
        assert_eq!(shown("a\n\tb\u{0}", &Hide, true), "a\n\tb ");
    }
}
