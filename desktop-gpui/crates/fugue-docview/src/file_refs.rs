//! The files a message names (FUG-496). The host read the text and listed each one (`file_refs` of the item's
//! annotations); the client opens only those and never reads a path out of the text itself.
//!
//! A code span has no click of its own in the Markdown view, so a listed one is wrapped in a link with a private
//! scheme that holds only its number in the host's list. The scheme is new at each start of the client, so that a
//! message cannot write such a link itself, however it encodes it.

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::{Arc, LazyLock};

use gpui::App;
use markdown::mdast::Node;

use fugue_store::{TranscriptFileRefAnnotation, TranscriptRowSpec, TranscriptTextAnnotations};

use crate::{anchors, depth, images};

static SCHEME: LazyLock<String> = LazyLock::new(|| format!("fugue-file-{:016x}:", RandomState::new().build_hasher().finish()));

/// A file to show, with the lines to mark, 1-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTarget {
    pub path: String,
    pub line: Option<u32>,
    pub line_end: Option<u32>,
    /// The `#name` behind a link to the file, to be gone to in it; none when a line is named.
    pub anchor: Option<String>,
}

impl FileTarget {
    /// `line` and `line_end` as the host sends them, where 0 is none.
    pub fn new(path: &str, line: u64, line_end: u64) -> Self {
        let kept = |line: u64| u32::try_from(line).ok().filter(|line| *line > 0);
        Self { path: path.to_owned(), line: kept(line), line_end: kept(line_end), anchor: None }
    }

    /// The path with its lines, as a tooltip says it.
    pub fn label(&self) -> String {
        match (self.line, self.line_end) {
            (Some(line), Some(end)) => format!("{}:{line}-{end}", self.path),
            (Some(line), None) => format!("{}:{line}", self.path),
            _ => self.path.clone(),
        }
    }
}

/// Hands a file to whoever shows files.
pub type OpenFile = Arc<dyn Fn(FileTarget, &mut App) + Send + Sync>;

fn notes(spec: &TranscriptRowSpec) -> Option<&TranscriptTextAnnotations> {
    spec.annotations.as_ref()
}

/// The longest link destination whose `#name` is read.
const NAMED: usize = 1024;

/// The file behind a link's destination, if the host listed it as one.
pub fn target(spec: &TranscriptRowSpec, url: &str) -> Option<FileTarget> {
    let notes = notes(spec)?;
    let file = match url.strip_prefix(SCHEME.as_str()) {
        Some(number) => notes.file_refs.get(number.parse::<usize>().ok()?).filter(|file| file.kind == "code"),
        None => notes.file_refs.iter().find(|file| file.kind == "link" && file.text == url),
    }?;
    // The host's path has no `#part`. A code span names a file and lines only.
    let named = file.kind == "link" && file.line == 0 && file.text.len() <= NAMED;
    let anchor = named.then(|| anchors::fragment(&file.text)).flatten();
    (!file.path.is_empty()).then(|| FileTarget { anchor, ..FileTarget::new(&file.path, file.line, file.line_end) })
}

/// The bytes of the whole code span around the content at `start..end`, backticks included.
fn span(source: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let before = source.get(..start)?.trim_end_matches(' ');
    let open = before.trim_end_matches('`');
    let ticks = before.len() - open.len();
    let after = source.get(end..)?.trim_start_matches(' ');
    let closing = after.len() - after.trim_start_matches('`').len();
    (ticks > 0 && ticks == closing).then(|| (open.len(), source.len() - after.len() + ticks))
}

/// The parser runs on the UI thread, so only a text that costs little to read has its spans made links: each byte
/// counts one, a backtick `TICK` more, and each line and each mark the parser has to pair `HEAVY` more. At `COST` the
/// worst texts measured take about 10 ms in a release build.
const COST: usize = 10_000;
const HEAVY: usize = 12;
const TICK: usize = 3;

fn cheap(source: &str) -> bool {
    let weight = |byte: u8| match byte {
        b'\n' | b'\r' | b'*' | b'_' | b'[' | b'|' => HEAVY,
        b'`' => TICK,
        _ => 0,
    };
    source.len() <= COST && source.len() + source.bytes().map(weight).sum::<usize>() <= COST
}

/// The texts read last, each with what was listed for it: a row that comes back into view is not parsed again.
const KEPT: usize = 64;

type Read = (String, Vec<TranscriptFileRefAnnotation>, Option<String>);

thread_local!(static READ: RefCell<VecDeque<Read>> = const { RefCell::new(VecDeque::new()) });

/// Where each code span of `source` starts, by the view's own parser: one in a code block is none, and one in the words
/// of a link or an image cannot hold another link.
fn open_spans(source: &str) -> HashSet<usize> {
    let mut found = HashSet::new();
    let Some(root) = depth::parse(source, true) else { return found };
    let mut stack = vec![&root];
    while let Some(node) = stack.pop() {
        if matches!(node, Node::Link(_) | Node::LinkReference(_) | Node::Image(_) | Node::ImageReference(_)) {
            continue;
        }
        if let (Node::InlineCode(_), Some(at)) = (node, node.position()) {
            found.insert(at.start.offset);
        }
        stack.extend(node.children().into_iter().flatten());
    }
    depth::dismantle(root);
    found
}

/// `source` with every code span the host listed as a file made a link; `None` when there is none.
pub fn linked(source: &str, spec: &TranscriptRowSpec) -> Option<String> {
    let listed = &notes(spec)?.file_refs;
    if !listed.iter().any(|file| file.kind == "code") || !cheap(source) {
        return None;
    }
    READ.with_borrow_mut(|read| {
        if let Some((.., out)) = read.iter().find(|(text, files, _)| text == source && files == listed) {
            return out.clone();
        }
        let out = rewritten(source, listed);
        read.truncate(KEPT - 1);
        read.push_front((source.to_owned(), listed.clone(), out.clone()));
        out
    })
}

fn rewritten(source: &str, listed: &[TranscriptFileRefAnnotation]) -> Option<String> {
    let open_spans = open_spans(source);
    let mut out = String::new();
    let mut done = 0;
    // The host lists them in order of their start.
    for (number, file) in listed.iter().enumerate().filter(|(_, file)| file.kind == "code") {
        let (start, end) = (file.start as usize, file.end as usize);
        // A range that does not hold the listed text belongs to another revision of the message.
        if source.get(start..end) != Some(file.text.as_str()) {
            continue;
        }
        let Some((open, close)) = span(source, start, end).filter(|(open, _)| *open >= done && open_spans.contains(open)) else {
            continue;
        };
        let before = source.get(done..open)?;
        // A `!` before a link would make it an image, which is not drawn.
        match before.strip_suffix('!').filter(|head| !images::escaped(head)) {
            Some(head) => {
                out.push_str(head);
                out.push_str("\\!");
            }
            None => out.push_str(before),
        }
        out.push('[');
        out.push_str(source.get(open..close)?);
        out.push_str(&format!("]({}{number})", *SCHEME));
        done = close;
    }
    if done == 0 {
        return None;
    }
    out.push_str(source.get(done..)?);
    Some(out)
}

#[cfg(test)]
#[path = "file_refs_tests.rs"]
mod tests;
