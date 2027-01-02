//! Scrubbing of untrusted server text and version strings (port of Go's `internal/database/errors.go`).

use unicode_general_category::{get_general_category, GeneralCategory};

/// Maximum length of a scrubbed server error message that leaves the host.
pub(crate) const MAX_SERVER_MESSAGE_BYTES: usize = 2 * 1024;
/// Maximum length of a cleaned notice string that leaves the host.
pub(crate) const MAX_NOTICE_BYTES: usize = 1024;
/// Maximum length of a cleaned server version string.
pub(crate) const MAX_VERSION_BYTES: usize = 256;
/// Replaces each occurrence of the password in server text.
pub(crate) const PASSWORD_MARKER: &str = "\u{2039}password\u{203a}";

/// Returns whether `text` contains any control, Unicode format (bidi) or U+FFFD character.
pub(crate) fn has_hidden(text: &str) -> bool {
    text.chars().any(|c| c.is_control() || get_general_category(c) == GeneralCategory::Format || c == char::REPLACEMENT_CHARACTER)
}

/// Drops control characters, Unicode format (bidi) characters and U+FFFD replacement characters.
pub(crate) fn strip_hidden(text: &str) -> String {
    text.chars()
        .filter(|&c| !c.is_control() && get_general_category(c) != GeneralCategory::Format && c != char::REPLACEMENT_CHARACTER)
        .collect()
}

/// Checks whether two characters match under simple Unicode case folding.
fn fold_equal(a: char, b: char) -> bool {
    if a == b {
        return true;
    }
    let mut al = a.to_lowercase();
    let mut bl = b.to_lowercase();
    if al.clone().eq(bl.clone()) {
        return true;
    }
    // Single-codepoint uppercase fallback covers characters like long-s / Kelvin sign.
    if let (Some(ac), Some(bc)) = (al.next(), bl.next()) {
        if al.next().is_none() && bl.next().is_none() && ac == bc {
            return true;
        }
    }
    a.to_uppercase().eq(b.to_uppercase())
}

/// Returns the byte length matched if `text` starts with `pw` under simple case folding.
fn fold_prefix(text: &str, pw: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for p in pw.chars() {
        let (_, c) = chars.next()?;
        if !fold_equal(c, p) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(idx, _)| idx))
}

/// Replaces every case-folded occurrence of `password` with [`PASSWORD_MARKER`], merging overlaps.
fn mask_password(text: &str, password: &str) -> String {
    if password.is_empty() {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut last = 0usize;
    let mut open: Option<(usize, usize)> = None;
    for (i, _) in text.char_indices() {
        let Some(matched) = fold_prefix(&text[i..], password) else { continue };
        let end = i + matched;
        match open {
            Some((start, span_end)) if i < span_end => open = Some((start, span_end.max(end))),
            Some((start, span_end)) => {
                out.push_str(&text[last..start]);
                out.push_str(PASSWORD_MARKER);
                last = span_end;
                open = Some((i, end));
            }
            None => open = Some((i, end)),
        }
    }
    let Some((start, span_end)) = open else { return text.to_owned() };
    out.push_str(&text[last..start]);
    out.push_str(PASSWORD_MARKER);
    out.push_str(&text[span_end..]);
    out
}

/// Returns the largest cut point `<= limit` on a UTF-8 boundary that does not split a marker.
fn cut_at(text: &str, limit: usize) -> usize {
    let mut cut = limit.min(text.len());
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut from = 0;
    while let Some(rel) = text[from..].find(PASSWORD_MARKER) {
        let start = from + rel;
        if start >= cut {
            break;
        }
        let end = start + PASSWORD_MARKER.len();
        if cut < end {
            cut = start;
            break;
        }
        from = end;
    }
    cut
}

/// Cleans untrusted server error text: strips hidden/control/bidi chars, masks every occurrence of
/// `password`, then caps at 2 KiB without splitting a UTF-8 character or a password marker.
/// Also returns whether the cleaned text exceeded the 2 KiB cap.
pub(crate) fn scrub_checked(text: &str, password: &[u8]) -> (String, bool) {
    let cleaned = strip_hidden(text);
    let pw_lossy = String::from_utf8_lossy(password);
    let pw_clean = strip_hidden(&pw_lossy);
    let masked = mask_password(&cleaned, &pw_clean);
    if masked.len() <= MAX_SERVER_MESSAGE_BYTES {
        return (masked, false);
    }
    let cut = cut_at(&masked, MAX_SERVER_MESSAGE_BYTES);
    (masked[..cut].to_owned(), true)
}

pub(crate) fn scrub(text: &str, password: &[u8]) -> String {
    scrub_checked(text, password).0
}

/// Cleans a server version string and caps it at 256 bytes.
pub(crate) fn clean_version(version: &str) -> String {
    let cleaned = strip_hidden(version);
    if cleaned.len() <= MAX_VERSION_BYTES {
        return cleaned;
    }
    let mut cut = MAX_VERSION_BYTES;
    while cut > 0 && !cleaned.is_char_boundary(cut) {
        cut -= 1;
    }
    cleaned[..cut].to_owned()
}

/// Cleans an untrusted column or type name (drops hidden/control/bidi chars).
pub(crate) fn clean_name(name: &str) -> String {
    strip_hidden(name)
}

/// Cleans an untrusted server notice: strips hidden/control/bidi chars, masks `password`,
/// and caps at 1 KiB on a UTF-8 char boundary without splitting a password marker.
/// Also returns whether the cleaned notice exceeded the 1 KiB cap.
pub(crate) fn clean_notice_checked(text: &str, password: &[u8]) -> (String, bool) {
    let cleaned = strip_hidden(text);
    let pw_lossy = String::from_utf8_lossy(password);
    let pw_clean = strip_hidden(&pw_lossy);
    let masked = mask_password(&cleaned, &pw_clean);
    if masked.len() <= MAX_NOTICE_BYTES {
        return (masked, false);
    }
    let cut = cut_at(&masked, MAX_NOTICE_BYTES);
    (masked[..cut].to_owned(), true)
}
