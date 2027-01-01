//! Which text the app can show as it is, and which field name looks like a secret's.

use unicode_general_category::{get_general_category, GeneralCategory};

/// Whether a field name looks like a secret's: one of the words between its underscores is
/// `passphrase`, `password`, `passwd`, `token`, `secret`, `keymaterial`, `apikey`, `privatekey`
/// or `credential`, or two of them are `key material`, `api key` or `private key`.
pub(crate) fn is_secret_name(name: &str) -> bool {
    let lowered = name.to_lowercase();
    let words: Vec<&str> = lowered.split('_').collect();
    let single = |word: &&str| {
        matches!(
            *word,
            "passphrase"
                | "password"
                | "passwd"
                | "token"
                | "secret"
                | "keymaterial"
                | "apikey"
                | "privatekey"
                | "credential"
                | "credentials"
        )
    };
    words.iter().any(single) || words.windows(2).any(|pair| matches!(pair, ["key", "material"] | ["api" | "private", "key"]))
}

/// Characters that show nothing although their category says they are letters, marks or symbols.
/// U+FE0F is left: emoji hold it.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{34F}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{2800}' | '\u{3164}' | '\u{FFA0}')
        || matches!(c, '\u{180B}'..='\u{180F}' | '\u{FE00}'..='\u{FE0E}' | '\u{E0000}'..='\u{E0FFF}')
        || matches!(c, '\u{1D159}' | '\u{16FE4}')
}

/// No control, format (which holds every bidirectional control), line or paragraph separator or
/// invisible character: what the user reads is what is there. Combining marks and jamo are
/// ordinary input.
pub(crate) fn is_clean(text: &str) -> bool {
    text.chars().all(|c| {
        !c.is_control()
            && !is_invisible(c)
            && !matches!(
                get_general_category(c),
                GeneralCategory::Format | GeneralCategory::LineSeparator | GeneralCategory::ParagraphSeparator
            )
    })
}
