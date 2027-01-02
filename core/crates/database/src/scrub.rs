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

fn escape_variant(pw: &str, bs_slash: bool, bs_sq: bool, bs_dq: bool, dbl_sq: bool, dbl_dq: bool) -> String {
    let mut out = String::with_capacity(pw.len());
    for c in pw.chars() {
        match c {
            '\\' if bs_slash => out.push_str(r"\\"),
            '\'' if bs_sq => out.push_str(r"\'"),
            '\'' if dbl_sq => out.push_str("''"),
            '"' if bs_dq => out.push_str(r#"\""#),
            '"' if dbl_dq => out.push_str("\"\""),
            _ => out.push(c),
        }
    }
    out
}

fn password_variants(pw: &str) -> Vec<String> {
    let raw = [
        pw.to_owned(),
        escape_variant(pw, false, false, false, true, false),
        escape_variant(pw, false, false, false, false, true),
        escape_variant(pw, true, true, true, false, false),
        escape_variant(pw, true, true, false, false, false),
        escape_variant(pw, true, false, true, false, false),
        escape_variant(pw, true, false, false, false, false),
        escape_variant(pw, true, false, false, true, false),
    ];
    let mut out = Vec::with_capacity(raw.len());
    for v in raw {
        if !v.is_empty() && !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

fn kmp_prefix(pat: &[char]) -> Vec<usize> {
    let mut pi = vec![0usize; pat.len()];
    let mut j = 0usize;
    for i in 1..pat.len() {
        while j > 0 && !fold_equal(pat[i], pat[j]) {
            j = pi[j - 1];
        }
        if fold_equal(pat[i], pat[j]) {
            j += 1;
            pi[i] = j;
        }
    }
    pi
}

fn mark_variant_matches(chars: &[(usize, char)], pat: &[char], best_end: &mut [usize]) {
    if pat.is_empty() || pat.len() > chars.len() {
        return;
    }
    let pi = kmp_prefix(pat);
    let mut j = 0usize;
    for (idx, &(_, c)) in chars.iter().enumerate() {
        while j > 0 && !fold_equal(c, pat[j]) {
            j = pi[j - 1];
        }
        if fold_equal(c, pat[j]) {
            j += 1;
            if j == pat.len() {
                let start = idx + 1 - pat.len();
                best_end[start] = best_end[start].max(idx + 1);
                j = pi[j - 1];
            }
        }
    }
}

/// Replaces every case-folded occurrence of `password` (and its SQL/quote-escaped copies) with
/// [`PASSWORD_MARKER`], merging overlaps in linear time.
fn mask_password(text: &str, password: &str) -> String {
    if password.is_empty() {
        return text.to_owned();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut best_end = vec![0usize; chars.len()];
    for variant in password_variants(password) {
        let pat: Vec<char> = variant.chars().collect();
        mark_variant_matches(&chars, &pat, &mut best_end);
    }
    let byte_at = |idx: usize| chars.get(idx).map_or(text.len(), |&(b, _)| b);
    let mut out = String::new();
    let mut last = 0usize;
    let mut open: Option<(usize, usize)> = None;
    for (start, &end) in best_end.iter().enumerate() {
        if end == 0 {
            continue;
        }
        match open {
            Some((s, e)) if start < e => open = Some((s, e.max(end))),
            Some((s, e)) => {
                out.push_str(&text[last..byte_at(s)]);
                out.push_str(PASSWORD_MARKER);
                last = byte_at(e);
                open = Some((start, end));
            }
            None => open = Some((start, end)),
        }
    }
    let Some((s, e)) = open else { return text.to_owned() };
    out.push_str(&text[last..byte_at(s)]);
    out.push_str(PASSWORD_MARKER);
    out.push_str(&text[byte_at(e)..]);
    out
}

/// Neutralizes any server-sent literal copy of [`PASSWORD_MARKER`] before masking.
fn neutralize_marker(text: &str) -> String {
    if text.contains(PASSWORD_MARKER) {
        text.replace(PASSWORD_MARKER, "<password>")
    } else {
        text.to_owned()
    }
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
    let cleaned = neutralize_marker(&strip_hidden(text));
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
    let cleaned = neutralize_marker(&strip_hidden(text));
    let pw_lossy = String::from_utf8_lossy(password);
    let pw_clean = strip_hidden(&pw_lossy);
    let masked = mask_password(&cleaned, &pw_clean);
    if masked.len() <= MAX_NOTICE_BYTES {
        return (masked, false);
    }
    let cut = cut_at(&masked, MAX_NOTICE_BYTES);
    (masked[..cut].to_owned(), true)
}
