//! What a write must pass before it touches the database: no secret, within the limits, English.

use crate::entry::Kind;
use crate::error::{contains_secret, invalid, too_large, Failure};
use crate::language::check_language;
use crate::ports::SecretScanner;
use crate::text;

const MAX_LABEL_CHARS: usize = 128;
const MAX_SUMMARY_CHARS: usize = 200;
const MAX_BODY_BYTES: usize = 8 * 1024;
const MAX_PINNED_BODY_BYTES: usize = 2 * 1024;
pub(crate) const MAX_KEYWORDS: usize = 20;
pub(crate) const KEYWORDS_OVER: &str = "memory keywords exceed 20 entries";
pub(crate) const ANCHORS_OVER: &str = "memory anchors exceed 32 entries";
const MAX_KEYWORD_CHARS: usize = 40;
/// The longest label.
pub(crate) const LABEL_CHARS: usize = MAX_LABEL_CHARS;

// The Go host has no limit on these (docs/adr/0016).
pub(crate) const MAX_REASON_BYTES: usize = 4 * 1024;
pub(crate) const MAX_SUCCESSOR_BYTES: usize = 1024;
pub(crate) const MAX_ANCHORS: usize = 32;
pub(crate) const MAX_ROOT_NAME_BYTES: usize = 256;
pub(crate) const MAX_REL_PATH_BYTES: usize = 4 * 1024;

/// The text of a write, as the checks see it.
#[derive(Default)]
pub(crate) struct Candidate<'a> {
    pub(crate) kind: Option<Kind>,
    pub(crate) label: &'a str,
    pub(crate) summary: &'a str,
    pub(crate) body: &'a str,
    pub(crate) keywords: &'a [String],
    pub(crate) anchors: Vec<(&'a str, &'a str)>,
    pub(crate) invalid_reason: &'a str,
    pub(crate) superseded_by: &'a str,
    /// Whether the write makes the entry valid, so that its content is checked.
    pub(crate) content: bool,
}

/// How many keywords and anchors there are comes first, so that no more of them than an entry may
/// have are scanned. Then the order is the Go host's: secrets, so that nothing else is said about
/// a text that holds one; then sizes; then the language.
pub(crate) fn check(scanner: &dyn SecretScanner, candidate: &Candidate<'_>) -> Result<(), Failure> {
    counts(candidate)?;
    secrets(scanner, candidate)?;
    bounds(candidate)?;
    if candidate.content {
        sizes(candidate)?;
        check_language(&format!("{}\n{}", candidate.summary, candidate.body))?;
    }
    Ok(())
}

fn counts(c: &Candidate<'_>) -> Result<(), Failure> {
    if c.keywords.len() > MAX_KEYWORDS {
        return Err(too_large(KEYWORDS_OVER));
    }
    if c.anchors.len() > MAX_ANCHORS {
        return Err(too_large(ANCHORS_OVER));
    }
    Ok(())
}

/// The Go host scans the first group; the successor and the anchor names are stored, shown and
/// exported as well (docs/adr/0016).
fn secrets(scanner: &dyn SecretScanner, c: &Candidate<'_>) -> Result<(), Failure> {
    let anchors = c.anchors.iter().flat_map(|&(root, path)| [root, path]);
    let fields = [c.label, c.summary, c.body, c.invalid_reason]
        .into_iter()
        .chain(c.keywords.iter().map(String::as_str))
        .chain([c.superseded_by])
        .chain(anchors);
    for field in fields.filter(|field| !field.is_empty()) {
        if let Some(kind) = scanner.kinds(field).first() {
            return Err(contains_secret(kind));
        }
    }
    Ok(())
}

fn bounds(c: &Candidate<'_>) -> Result<(), Failure> {
    if c.invalid_reason.len() > MAX_REASON_BYTES {
        return Err(too_large("memory invalidation reason exceeds size limit"));
    }
    if c.superseded_by.len() > MAX_SUCCESSOR_BYTES {
        return Err(too_large("memory superseded_by exceeds size limit"));
    }
    if c.anchors.iter().any(|(root, path)| root.len() > MAX_ROOT_NAME_BYTES || path.len() > MAX_REL_PATH_BYTES) {
        return Err(too_large("memory anchor exceeds size limit"));
    }
    Ok(())
}

fn sizes(c: &Candidate<'_>) -> Result<(), Failure> {
    let Some(kind) = c.kind else { return Err(invalid("invalid workspace memory kind")) };
    one_line(c.label, MAX_LABEL_CHARS, "label", "memory label exceeds 128 characters")?;
    one_line(c.summary, MAX_SUMMARY_CHARS, "summary", "memory summary exceeds 200 characters")?;
    let most = if kind == Kind::Pinned { MAX_PINNED_BODY_BYTES } else { MAX_BODY_BYTES };
    if c.body.len() > most {
        return Err(too_large("memory body exceeds size limit"));
    }
    for keyword in c.keywords {
        if text::blank(keyword) {
            return Err(invalid("memory keyword must not be empty"));
        }
        if keyword.chars().count() > MAX_KEYWORD_CHARS {
            return Err(too_large("memory keyword exceeds 40 characters"));
        }
    }
    Ok(())
}

fn one_line(value: &str, most: usize, name: &str, long: &str) -> Result<(), Failure> {
    if text::blank(value) {
        return Err(invalid(&format!("memory {name} is required")));
    }
    if value.contains(['\r', '\n']) {
        return Err(invalid(&format!("memory {name} must be a single line")));
    }
    if value.chars().count() > most {
        return Err(too_large(long));
    }
    Ok(())
}
