//! Reads a `fugue-memory/1` file. A broken frontmatter or text between entries refuses the file; a
//! broken entry is kept with its reason, so the others can still be imported. The file is
//! untrusted: every scan is linear and what it can make the host hold is bounded.
//!
//! A body is skipped by its length, which the last line of its metadata fence says, whether or not
//! the metadata is taken: no text inside a body is ever read as an entry. Where a block cannot be
//! skipped like that, the file is damaged and nothing after it is read.

use crate::entry::{Anchor, Author, Entry, Freshness, Kind, Provenance, Validity};
use crate::error::{import_invalid, Failure};
use crate::export::{CLOSE_MARKER, EXPORT_MAX_BYTES, FORMAT, OPEN_MARKER};
use crate::time::Time;
use crate::yaml::read::{document, Node, Refused};

const MAX_ENTRIES: usize = 20_000;
const MAX_FRONTMATTER_BYTES: usize = 64 * 1024;
const MAX_METADATA_BYTES: usize = 1024 * 1024;
const MAX_ID_BYTES: usize = 256;
const MAX_HASH_BYTES: usize = 128;
const FENCE_END: &str = "\n```\n";
const LENGTH_KEY: &str = "body_bytes";
const BROKEN: &str = "entry yaml metadata is invalid or contains unknown fields";

/// One entry block.
pub(crate) struct Block {
    /// The heading, whole: it is shortened only after it was scanned.
    pub(crate) label: String,
    /// The entry, for no workspace yet, or why it is rejected.
    pub(crate) entry: Result<Box<Entry>, String>,
}

/// A file.
pub(crate) struct Decoded {
    pub(crate) workspace: String,
    pub(crate) exported_at: Time,
    pub(crate) blocks: Vec<Block>,
    /// The last block could not be skipped, so what follows it was not read.
    pub(crate) damaged: bool,
}

pub(crate) fn file(content: &[u8]) -> Result<Decoded, Failure> {
    if content.len() > EXPORT_MAX_BYTES {
        return Err(import_invalid("memory import file exceeds 32 MiB limit"));
    }
    let text = std::str::from_utf8(content).map_err(|_| import_invalid("memory import file is not valid UTF-8"))?;
    let (workspace, exported_at, mut at) = frontmatter(text)?;
    let (mut blocks, mut damaged) = (Vec::new(), false);
    while let Some(start) = next_block(text, at)? {
        if blocks.len() == MAX_ENTRIES {
            return Err(import_invalid("memory import file has too many entries"));
        }
        let (block, after) = block(text, start);
        blocks.push(block);
        let Some(after) = after else {
            damaged = true;
            break;
        };
        at = after;
    }
    Ok(Decoded { workspace, exported_at, blocks, damaged })
}

fn frontmatter(text: &str) -> Result<(String, Time, usize), Failure> {
    let rest = text.strip_prefix("---\n").ok_or_else(|| import_invalid("memory import file must begin with YAML frontmatter (---)"))?;
    let (head, end) = match rest.find("\n---\n") {
        Some(at) => (&rest[..at], 4 + at + 5),
        None if rest.ends_with("\n---") => (&rest[..rest.len() - 4], text.len()),
        None if rest == "---" => ("", text.len()),
        None => return Err(import_invalid("unterminated YAML frontmatter")),
    };
    if head.trim().is_empty() {
        return Err(import_invalid("empty YAML frontmatter"));
    }
    let broken = || import_invalid("invalid YAML frontmatter");
    if head.len() > MAX_FRONTMATTER_BYTES {
        return Err(broken());
    }
    let fields = match document(head) {
        Ok(Node::Mapping(fields)) => fields,
        Err(Refused::LineSeparator) => {
            return Err(import_invalid("YAML frontmatter holds a raw U+0085, U+2028 or U+2029 line separator"));
        }
        _ => return Err(broken()),
    };
    let (mut format, mut workspace, mut exported_at) = (String::new(), String::new(), String::new());
    for (key, value) in fields {
        let field = match key.as_str() {
            "format" => &mut format,
            "workspace" => &mut workspace,
            "exported_at" => &mut exported_at,
            _ => return Err(broken()),
        };
        *field = string(value).ok_or_else(broken)?;
    }
    if format != FORMAT {
        return Err(import_invalid("unsupported memory export format version"));
    }
    let exported_at =
        Time::parse_rfc3339(exported_at.trim()).ok_or_else(|| import_invalid("memory import frontmatter exported_at must be RFC 3339"))?;
    Ok((workspace, exported_at, end))
}

/// The line at `at` without its line feed, and where the next starts.
fn line(text: &str, at: usize) -> (&str, usize) {
    match text[at..].find('\n') {
        Some(end) => (&text[at..at + end], at + end + 1),
        None => (&text[at..], text.len()),
    }
}

/// Where the body of the next entry block starts, past blank lines.
fn next_block(text: &str, mut at: usize) -> Result<Option<usize>, Failure> {
    while at < text.len() {
        let (content, next) = line(text, at);
        match content.trim() {
            "" => at = next,
            OPEN_MARKER => return Ok(Some(next)),
            _ => return Err(import_invalid("unexpected content outside entry blocks")),
        }
    }
    Ok(None)
}

/// The heading of a block and where its metadata starts, if both are there.
fn heading(text: &str, mut at: usize) -> (&str, Option<usize>) {
    let mut label = None;
    while let Some(end) = text[at..].find('\n') {
        let content = &text[at..at + end];
        let next = at + end + 1;
        if content == OPEN_MARKER || content == CLOSE_MARKER {
            break;
        }
        if content == "```yaml" {
            return (label.unwrap_or_default(), label.is_some().then_some(next));
        }
        match content.strip_prefix("## ") {
            Some(found) if label.is_none() => label = Some(found),
            _ if content.trim().is_empty() => {}
            _ => break,
        }
        at = next;
    }
    (label.unwrap_or_default(), None)
}

/// The length of the body after a metadata fence: its last line, `body_bytes: N` in plain digits,
/// as both hosts write it, and the only line with that key. It does not depend on the YAML being
/// taken, so a refused entry is still skipped whole.
fn body_length(fence: &str) -> Option<usize> {
    let (before, last) = fence.rsplit_once('\n').unwrap_or(("", fence));
    let digits = last.strip_prefix(LENGTH_KEY)?.strip_prefix(": ")?;
    let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    let once = !before.split('\n').any(|line| line.starts_with(LENGTH_KEY));
    (plain && once).then(|| digits.parse().ok()).flatten()
}

/// Why a block whose metadata is taken cannot be skipped.
fn not_skipped(meta: &Meta, fence: &str, remaining: usize) -> &'static str {
    if !usize::try_from(meta.body_bytes).is_ok_and(|length| length <= remaining) {
        "entry body_bytes exceeds remaining file length"
    } else if body_length(fence).is_none() {
        "entry body_bytes must be the last line of the yaml metadata, written once in plain digits"
    } else {
        "missing closing <!-- /fugue:entry --> marker at body_bytes boundary"
    }
}

/// One block that starts at `start`, and where to go on; nowhere when its end cannot be told.
fn block(text: &str, start: usize) -> (Block, Option<usize>) {
    let (label, metadata) = heading(text, start);
    let label = label.to_owned();
    let lost = |reason: &str| (Block { label: label.clone(), entry: Err(reason.to_owned()) }, None);
    let Some(metadata) = metadata else {
        return lost("entry block is missing heading or yaml metadata fence");
    };
    // A fence that closes at once has no metadata, and a later one would be a body's.
    let closing = Some(&text[metadata..]).filter(|rest| !rest.starts_with(&FENCE_END[1..])).and_then(|rest| rest.find(FENCE_END));
    let Some(end) = closing.map(|at| metadata + at) else {
        return lost("entry block yaml fence is unterminated");
    };
    let (fence, body_at) = (&text[metadata..end], end + FENCE_END.len());
    let meta = Meta::read(fence);
    let framed = body_length(fence)
        .filter(|&length| length <= text.len() - body_at)
        .map(|length| body_at + length)
        .and_then(|body_end| closed(text, body_end).map(|after| (body_end, after)));
    let Some((body_end, after)) = framed else {
        return lost(match &meta {
            Ok(meta) => not_skipped(meta, fence, text.len() - body_at),
            Err(reason) => reason,
        });
    };
    let body = &text[body_at..body_end];
    let entry = meta.and_then(|meta| match usize::try_from(meta.body_bytes) == Ok(body.len()) {
        true => meta.entry(body),
        // The YAML says another length than the line the body was skipped by.
        false => Err(BROKEN),
    });
    (Block { label, entry: entry.map(Box::new).map_err(str::to_owned) }, Some(after))
}

/// Past the closing marker that must follow a body. A length that cuts a character is not
/// followed by one.
fn closed(text: &str, body_end: usize) -> Option<usize> {
    let after = body_end + 1 + CLOSE_MARKER.len();
    let bytes = text.as_bytes();
    let marker = bytes.get(body_end..after)?;
    if marker.first() != Some(&b'\n') || &marker[1..] != CLOSE_MARKER.as_bytes() {
        return None;
    }
    match bytes.get(after..) {
        Some([]) => Some(after),
        Some([b'\n', ..]) => Some(after + 1),
        Some([b'\r', b'\n', ..]) => Some(after + 2),
        _ => None,
    }
}

/// A scalar as text; a plain null is empty.
fn string(node: Node) -> Option<String> {
    match node {
        Node::Scalar { text, plain } if plain && is_null(&text) => Some(String::new()),
        Node::Scalar { text, .. } => Some(text),
        _ => None,
    }
}

fn is_null(text: &str) -> bool {
    matches!(text, "" | "~" | "null" | "Null" | "NULL")
}

fn sequence(node: Node) -> Option<Vec<Node>> {
    match node {
        Node::Sequence(items) => Some(items),
        Node::Scalar { text, plain: true } if is_null(&text) => Some(Vec::new()),
        _ => None,
    }
}

/// A plain decimal integer.
fn integer(node: &Node) -> Option<i64> {
    let Node::Scalar { text, plain: true } = node else { return None };
    let digits = text.strip_prefix('-').unwrap_or(text);
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

fn flag(node: &Node) -> Option<bool> {
    let Node::Scalar { text, plain: true } = node else { return None };
    match text.as_str() {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

fn anchor(node: Node) -> Option<Anchor> {
    let Node::Mapping(fields) = node else { return None };
    let mut anchor = Anchor::default();
    for (key, value) in fields {
        let field = match key.as_str() {
            "root" => &mut anchor.root_name,
            "path" => &mut anchor.rel_path,
            "hash" => &mut anchor.content_hash,
            _ => return None,
        };
        *field = string(value)?;
    }
    Some(anchor)
}

/// The metadata fence of a block.
#[derive(Default)]
struct Meta {
    id: String,
    kind: String,
    label: String,
    summary: String,
    keywords: Vec<String>,
    anchors: Vec<Anchor>,
    author: String,
    verified: bool,
    validity: String,
    invalid_reason: String,
    superseded_by: String,
    updated_at: String,
    revision: u64,
    body_bytes: i64,
}

impl Meta {
    fn read(text: &str) -> Result<Self, &'static str> {
        if text.trim().is_empty() {
            return Err("entry yaml metadata block is empty");
        }
        if text.len() > MAX_METADATA_BYTES {
            return Err(BROKEN);
        }
        let fields = match document(text) {
            Ok(Node::Mapping(fields)) => fields,
            Err(Refused::LineSeparator) => return Err("entry yaml metadata holds a raw U+0085, U+2028 or U+2029 line separator"),
            Err(Refused::TooMany(over)) => return Err(over),
            Err(Refused::Indented) => return Err("entry has a multi-line keyword or anchor that starts with a space or a line feed"),
            _ => return Err(BROKEN),
        };
        let mut meta = Self::default();
        let (mut verified, mut body_bytes) = (None, None);
        for (key, value) in fields {
            let null = matches!(&value, Node::Scalar { text, plain: true } if is_null(text));
            let taken = match key.as_str() {
                "id" => string(value).map(|v| meta.id = v),
                "kind" => string(value).map(|v| meta.kind = v),
                "label" => string(value).map(|v| meta.label = v),
                "summary" => string(value).map(|v| meta.summary = v),
                "keywords" => sequence(value).and_then(|items| items.into_iter().map(string).collect()).map(|v| meta.keywords = v),
                "anchors" => sequence(value).and_then(|items| items.into_iter().map(anchor).collect()).map(|v| meta.anchors = v),
                "author" => string(value).map(|v| meta.author = v),
                "validity" => string(value).map(|v| meta.validity = v),
                "invalid_reason" => string(value).map(|v| meta.invalid_reason = v),
                "superseded_by" => string(value).map(|v| meta.superseded_by = v),
                "updated_at" => string(value).map(|v| meta.updated_at = v),
                "verified" if null => Some(()),
                "verified" => flag(&value).map(|v| verified = Some(v)),
                "revision" if null => Some(()),
                "revision" => integer(&value).and_then(|v| u64::try_from(v).ok()).map(|v| meta.revision = v),
                "body_bytes" if null => Some(()),
                "body_bytes" => integer(&value).map(|v| body_bytes = Some(v)),
                _ => None,
            };
            taken.ok_or(BROKEN)?;
        }
        meta.body_bytes = body_bytes.ok_or("entry yaml metadata is missing body_bytes")?;
        meta.verified = verified.ok_or("entry yaml metadata is missing verified flag")?;
        Ok(meta)
    }

    fn entry(self, body: &str) -> Result<Entry, &'static str> {
        if self.id.trim().is_empty() {
            return Err("entry id is required");
        }
        // The id is shown in answers and envelopes (docs/adr/0016).
        if self.id.len() > MAX_ID_BYTES || self.id.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("entry id is not valid");
        }
        let kind = Kind::parse(&self.kind).ok_or("invalid workspace memory kind")?;
        let author = Author::parse(&self.author).ok_or("invalid workspace memory author")?;
        let validity = Validity::parse(&self.validity).ok_or("invalid workspace memory validity")?;
        let updated_at = Time::parse_rfc3339(self.updated_at.trim()).ok_or("entry updated_at must be RFC 3339")?;
        for anchor in &self.anchors {
            if anchor.root_name.trim().is_empty() || anchor.rel_path.trim().is_empty() {
                return Err("anchor root and path are required");
            }
            if anchor.content_hash.len() > MAX_HASH_BYTES {
                return Err("anchor hash is not valid");
            }
        }
        Ok(Entry {
            id: self.id,
            workspace_id: String::new(),
            kind,
            label: self.label,
            summary: self.summary,
            body: body.to_owned(),
            keywords: self.keywords,
            anchors: self.anchors,
            anchor_statuses: Vec::new(),
            author,
            verified: self.verified,
            validity,
            invalid_reason: self.invalid_reason,
            superseded_by: self.superseded_by,
            provenance: Provenance::default(),
            revision: self.revision,
            updated_at,
            freshness: Freshness::Unknown,
        })
    }
}
