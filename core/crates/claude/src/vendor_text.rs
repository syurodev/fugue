//! The one vendor text shown as written: an informational or notification banner. It is untrusted
//! and rendered as plain text only.

use fugue_transcript::Redactor;
use fugue_vendor_contract::is_format;

const MAX_BYTES: usize = 2048;
/// Read past the cap so that the mask sees the whole of a value the cut would split.
const MASK_MARGIN: usize = 4096;

/// Drops control and format characters except newlines, collapses runs of blank lines, trims and
/// cuts at about 2 KiB.
pub(crate) fn sanitize(redactor: &dyn Redactor, raw: &str) -> String {
    sanitize_within(redactor, raw, MAX_BYTES)
}

/// [`sanitize`] with a cap of `max` bytes.
pub(crate) fn sanitize_within(redactor: &dyn Redactor, raw: &str, max: usize) -> String {
    let mut out = String::new();
    let mut newlines = 0;
    for c in raw.chars() {
        if out.is_empty() && c.is_whitespace() {
            continue;
        }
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
        if out.len() > max + MASK_MARGIN && !c.is_whitespace() {
            break;
        }
    }
    let text = out.trim();
    if text.len() <= max {
        return text.to_owned();
    }
    format!("{}\u{2026}", crate::redact::cut(redactor, text, max).trim())
}
