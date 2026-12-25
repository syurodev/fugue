//! The one vendor text shown as written: an informational or notification banner. It is untrusted
//! and rendered as plain text only.

use fugue_vendor_contract::is_format;

const MAX_BYTES: usize = 2048;

/// Drops control and format characters except newlines, collapses runs of blank lines, trims and
/// cuts at about 2 KiB.
pub(crate) fn sanitize(raw: &str) -> String {
    let mut out = String::new();
    let mut newlines = 0;
    for c in raw.chars() {
        if c == '\n' {
            newlines += 1;
            if newlines <= 2 {
                out.push(c);
            }
        } else {
            let c = if c == '\t' { ' ' } else { c };
            if !c.is_control() && !is_format(c) {
                newlines = 0;
                out.push(c);
            }
        }
        // One past the cap says that a cut is needed; the rest cannot change the result.
        if out.len() > MAX_BYTES && !c.is_whitespace() {
            break;
        }
    }
    let text = out.trim();
    if text.len() <= MAX_BYTES {
        return text.to_owned();
    }
    format!("{}\u{2026}", crate::limits::prefix(text, MAX_BYTES).trim())
}
