//! The cleaning every piece of vendor text goes through before it is shown or logged.

use std::sync::LazyLock;

use regex::Regex;

/// The longest session title the host keeps.
pub const MAX_TITLE_CHARS: usize = 256;
/// The longest slash command description the host keeps.
pub const MAX_DESCRIPTION_CHARS: usize = 200;
/// Bounds on the vendor text carried next to a quota window.
pub const MAX_QUOTA_GROUP_CHARS: usize = 40;
/// See [`MAX_QUOTA_GROUP_CHARS`].
pub const MAX_QUOTA_LABEL_CHARS: usize = 24;
const MAX_LOG_LABEL: usize = 64;

// A pattern that did not compile would match everything, so that the character is dropped.
static FORMAT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{Cf}").ok());
static PRIVATE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{Co}").ok());

fn matches(pattern: &LazyLock<Option<Regex>>, c: char) -> bool {
    let mut buffer = [0; 4];
    pattern.as_ref().is_none_or(|p| p.is_match(c.encode_utf8(&mut buffer)))
}

/// Go's `unicode.Is(unicode.Cf, c)`: bidi controls, zero-width characters and other format marks.
pub fn is_format(c: char) -> bool {
    !c.is_ascii() && matches(&FORMAT, c)
}

fn is_private_use(c: char) -> bool {
    !c.is_ascii() && matches(&PRIVATE, c)
}

/// One plain line: whitespace runs collapse to one space, dropped characters vanish, at most
/// `limit` characters are kept. The flag says the text was cut. The scan stops at the cap.
fn one_line(raw: &str, limit: usize, dropped: impl Fn(char) -> bool) -> (String, bool) {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in raw.chars() {
        if c.is_whitespace() {
            space = count > 0;
            continue;
        }
        if dropped(c) {
            continue;
        }
        if space {
            out.push(' ');
            count += 1;
            space = false;
        }
        if count >= limit {
            return (out, true);
        }
        out.push(c);
        count += 1;
    }
    (out, false)
}

fn ellipsize(text: &str, limit: usize) -> String {
    text.chars().take(limit.saturating_sub(1)).collect()
}

/// How much cleaned text is masked before it is cut: far more than any cap, so that the cut never
/// splits a value the mask would have recognised.
const MASK_SCAN_CHARS: usize = 64 * 1024;

/// A vendor session title as one line; empty means the session has none.
pub fn sanitize_title(raw: &str) -> String {
    sanitize_title_masked(raw, |text| text)
}

/// [`sanitize_title`] with `mask` applied to the cleaned line before it is cut.
pub fn sanitize_title_masked(raw: &str, mask: impl FnOnce(String) -> String) -> String {
    let (text, _) = one_line(raw, MASK_SCAN_CHARS, char::is_control);
    let text = mask(text);
    if text.chars().count() > MAX_TITLE_CHARS {
        return ellipsize(&text, MAX_TITLE_CHARS) + "\u{2026}";
    }
    text
}

/// A slash command description as one line without control or format characters.
pub fn sanitize_description(raw: &str) -> String {
    sanitize_description_masked(raw, |text| text)
}

/// [`sanitize_description`] with `mask` applied to the cleaned line before it is cut.
pub fn sanitize_description_masked(raw: &str, mask: impl FnOnce(String) -> String) -> String {
    let (text, _) = one_line(raw, MASK_SCAN_CHARS, |c| c.is_control() || is_format(c));
    let text = mask(text);
    if text.chars().count() > MAX_DESCRIPTION_CHARS {
        return ellipsize(&text, MAX_DESCRIPTION_CHARS).trim_end_matches(' ').to_owned() + "\u{2026}";
    }
    text
}

/// Vendor display text next to a quota window, cut at `limit` characters.
pub fn sanitize_quota_text(raw: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in raw.chars() {
        if c.is_whitespace() {
            space = count > 0;
            continue;
        }
        if c == char::REPLACEMENT_CHARACTER || c.is_control() || is_format(c) || is_private_use(c) {
            continue;
        }
        if count >= limit || (space && count + 1 >= limit) {
            break;
        }
        if space {
            out.push(' ');
            count += 1;
            space = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Keeps `[A-Za-z0-9_./:-]`, turns every other byte into `_` and cuts at 64: a vendor label that is
/// safe to log or to show.
pub fn sanitize_label(label: &str) -> String {
    label
        .bytes()
        .take(MAX_LOG_LABEL)
        .map(|b| if b.is_ascii_alphanumeric() || b"_./:-".contains(&b) { char::from(b) } else { '_' })
        .collect()
}
