//! The inline reader, one line at a time. It is linear in the text: a line's bracket pairs are matched
//! once, a link's text is read again only to a small depth, and every step is paid for from a
//! per-message budget, so a hostile message ends the scan early (`truncated`).
//!
//! It works on bytes. Text is sliced only next to an ASCII delimiter, which is a character boundary.

use crate::fileref::parse_file_ref;

use super::{Collected, FILE_REF_CODE};

/// How deep a link's text is read as a span of its own.
const MAX_DEPTH: usize = 8;

const UNMATCHED: usize = usize::MAX;

struct Scanner<'a> {
    found: &'a mut Collected,
    budget: i64,
    stopped: bool,
    /// The state of the line being read: the closing bracket of each `[`, and where its next `>` is.
    matching: Vec<usize>,
    stack: Vec<usize>,
    next_gt: usize,
    no_gt: bool,
}

/// Walks the lines of `text`, skipping fenced code blocks. Gives the steps spent.
pub(super) fn scan_text(found: &mut Collected, text: &str, budget: i64) -> i64 {
    let mut scanner = Scanner { found, budget, stopped: false, matching: Vec::new(), stack: Vec::new(), next_gt: 0, no_gt: false };
    let mut fence: &str = "";
    let mut offset = 0;
    for line in text.split('\n') {
        if offset >= text.len() || scanner.stopped {
            break;
        }
        let marker = fence_marker(line);
        if !marker.is_empty() {
            if fence.is_empty() {
                fence = marker;
            } else if marker.bytes().next() == fence.bytes().next() && marker.len() >= fence.len() {
                fence = "";
            }
        } else if fence.is_empty() {
            scanner.scan_line(line, offset);
        }
        offset += line.len() + 1;
    }
    budget - scanner.budget
}

/// The run of three or more backticks or tildes that opens a line, up to three spaces in.
fn fence_marker(line: &str) -> &str {
    let trimmed = line.trim_start_matches(' ');
    let Some(first) = trimmed.chars().next().filter(|&c| c == '`' || c == '~') else { return "" };
    let run = trimmed.len() - trimmed.trim_start_matches(first).len();
    if line.len() - trimmed.len() > 3 || run < 3 {
        return "";
    }
    trimmed.get(..run).unwrap_or("")
}

fn run_of(bytes: &[u8], from: usize, of: u8) -> usize {
    bytes.iter().skip(from).take_while(|&&b| b == of).count()
}

fn find(bytes: &[u8], from: usize, of: u8) -> Option<usize> {
    bytes.get(from..)?.iter().position(|&b| b == of)
}

fn slice(line: &str, from: usize, to: usize) -> &str {
    line.get(from..to).unwrap_or("")
}

/// Whether `text` starts, in any case, with `http://` or `https://`, or with `mailto:` when `mail`.
fn has_url_prefix(text: &[u8], mail: bool) -> bool {
    let starts = |prefix: &str| text.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix.as_bytes()));
    starts("http://") || starts("https://") || mail && starts("mailto:")
}

/// Drops the punctuation that ends a sentence and a closing bracket that has no opener in the address.
fn trim_url_end(mut target: &str) -> &str {
    let count = |c: char| i64::try_from(target.matches(c).count()).unwrap_or(0);
    let (mut parens, mut squares) = (count('(') - count(')'), count('[') - count(']'));
    while let Some(last) = target.bytes().last() {
        match last {
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b'\'' | b'"' | b'*' | b'_' | b'~' => {}
            b')' if parens < 0 => parens += 1,
            b']' if squares < 0 => squares += 1,
            _ => break,
        }
        target = target.get(..target.len() - 1).unwrap_or("");
    }
    target
}

impl Scanner<'_> {
    /// Pays `steps` of work and says whether the scan may go on.
    fn spend(&mut self, steps: usize) -> bool {
        if self.stopped {
            return false;
        }
        self.budget -= i64::try_from(steps).unwrap_or(i64::MAX);
        if self.budget < 0 {
            self.stopped = true;
            self.found.out.truncated = true;
            self.budget = 0;
            return false;
        }
        true
    }

    fn scan_line(&mut self, line: &str, base: usize) {
        self.no_gt = false;
        self.next_gt = 0;
        self.matching.clear();
        if line.contains('[') {
            self.match_brackets(line.as_bytes());
        }
        self.scan_span(line, base, 0, line.len(), 0);
    }

    /// Finds the `]` that closes each `[`, in one pass, nesting brackets and honouring escapes.
    fn match_brackets(&mut self, line: &[u8]) {
        self.matching.resize(line.len(), UNMATCHED);
        self.stack.clear();
        let mut at = 0;
        while let Some(&byte) = line.get(at) {
            match byte {
                b'\\' => at += 1,
                b'[' => self.stack.push(at),
                b']' => {
                    if let Some(slot) = self.stack.pop().and_then(|open| self.matching.get_mut(open)) {
                        *slot = at;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        self.spend(line.len());
    }

    /// Reads `line[from..to]`; a link's text is read again as a span of its own.
    fn scan_span(&mut self, line: &str, base: usize, from: usize, to: usize, depth: usize) {
        let mut at = from;
        while at < to && self.spend(1) {
            at = self.scan_at(line, base, at, depth);
        }
    }

    /// Reads what starts at `at` and returns where the scan goes on.
    fn scan_at(&mut self, line: &str, base: usize, at: usize, depth: usize) -> usize {
        let bytes = line.as_bytes();
        match bytes.get(at) {
            Some(b'\\') => at + 2,
            Some(b'`') => self.code_span(line, base, at),
            Some(b'!') if bytes.get(at + 1) == Some(&b'[') => self.bracket(line, base, at + 1, depth, true),
            Some(b'[') => self.bracket(line, base, at, depth, false),
            Some(b'<') => self.autolink(line, at),
            // A URL inside a word (`xhttps://`) is not a link.
            Some(b'h' | b'H') if at == 0 || !bytes.get(at - 1).is_some_and(u8::is_ascii_alphanumeric) => self.bare_url(line, at),
            _ => at + 1,
        }
    }

    /// A backtick span at `at`; content that names a file becomes a file reference.
    fn code_span(&mut self, line: &str, base: usize, at: usize) -> usize {
        let bytes = line.as_bytes();
        let run = run_of(bytes, at, b'`');
        let open = at + run;
        let mut from = open;
        while from < line.len() {
            let Some(next) = find(bytes, from, b'`') else { break };
            let start = from + next;
            let length = run_of(bytes, start, b'`');
            if !self.spend(next + length) {
                return line.len();
            }
            if length == run {
                let content = slice(line, open, start);
                if self.found.folders.len() < super::MAX_FILE_REFS {
                    self.found.folders.extend(super::folders::folder_of(content).map(str::to_owned));
                }
                if let Some(file) = parse_file_ref(content) {
                    let text = content.trim();
                    let begin = base + open + (content.len() - content.trim_start().len());
                    self.found.add_file_ref(FILE_REF_CODE, begin, begin + text.len(), text.to_string(), file);
                }
                return start + length;
            }
            from = start + length;
        }
        open
    }

    /// `[text](target)` with the `[` at `at`. A link is recorded and its text is read on its own (an
    /// image can be a link's text), so its target is not read again as a bare URL; an image skips its
    /// construct.
    fn bracket(&mut self, line: &str, base: usize, at: usize, depth: usize, image: bool) -> usize {
        if self.matching.is_empty() || !image && depth >= MAX_DEPTH {
            return at + 1;
        }
        let closing = self.matching.get(at).copied().unwrap_or(UNMATCHED);
        if closing == UNMATCHED || line.as_bytes().get(closing + 1) != Some(&b'(') {
            return at + 1;
        }
        let Some((target, after)) = self.read_destination(line, closing + 2) else { return at + 1 };
        if image {
            self.found.add_image(target, slice(line, at + 1, closing));
            return after;
        }
        self.found.add_link(target);
        self.scan_span(line, base, at + 1, closing, depth + 1);
        after
    }

    /// A link target from `at`, `<...>` or up to a space or the unbalanced `)`, then an optional title,
    /// then the `)`. Gives the target and the byte after the `)`.
    fn read_destination<'t>(&mut self, line: &'t str, mut at: usize) -> Option<(&'t str, usize)> {
        let bytes = line.as_bytes();
        at += run_of(bytes, at, b' ');
        let (target, after) = self.read_target(line, at)?;
        let Some(closing) = find(bytes, after, b')') else {
            self.spend(line.len().saturating_sub(after));
            return None;
        };
        self.spend(closing);
        let rest = slice(line, after, after + closing).trim();
        (rest.is_empty() || rest.starts_with(['"', '\''])).then_some((target, after + closing + 1))
    }

    fn read_target<'t>(&mut self, line: &'t str, mut at: usize) -> Option<(&'t str, usize)> {
        let bytes = line.as_bytes();
        if bytes.get(at) == Some(&b'<') {
            let Some(end) = find(bytes, at, b'>') else {
                self.spend(line.len() - at);
                return None;
            };
            self.spend(end);
            return Some((slice(line, at + 1, at + end), at + end + 1));
        }
        let start = at;
        let mut depth = 0usize;
        while let Some(&byte) = bytes.get(at).filter(|&&b| b != b' ') {
            match byte {
                b'\\' => at += 1,
                b'(' => depth += 1,
                b')' if depth == 0 => {
                    self.spend(at - start);
                    return Some((slice(line, start, at), at));
                }
                b')' => depth -= 1,
                _ => {}
            }
            at += 1;
        }
        self.spend(at.min(line.len()).saturating_sub(start));
        if at > line.len() {
            return None;
        }
        Some((slice(line, start, at), at))
    }

    /// `<http://...>` or `<mailto:...>` with the `<` at `at`. The next `>` is looked for once: a later
    /// `<` before it shares it, and a line with none is not searched again.
    fn autolink(&mut self, line: &str, at: usize) -> usize {
        if self.no_gt {
            return at + 1;
        }
        // Zero stands for none found yet: a `>` never precedes the `<` that looks for it.
        if self.next_gt <= at {
            let Some(end) = find(line.as_bytes(), at, b'>') else {
                self.no_gt = true;
                self.spend(line.len() - at);
                return at + 1;
            };
            self.next_gt = at + end;
            self.spend(end);
        }
        let inner = slice(line, at + 1, self.next_gt);
        if has_url_prefix(inner.as_bytes(), true) && !inner.contains([' ', '<']) {
            self.found.add_link(inner);
            return self.next_gt + 1;
        }
        at + 1
    }

    /// An http(s) URL that stands in the text, up to a space or `<`.
    fn bare_url(&mut self, line: &str, at: usize) -> usize {
        let bytes = line.as_bytes();
        if !has_url_prefix(bytes.get(at..).unwrap_or_default(), false) {
            return at + 1;
        }
        let end =
            bytes.get(at..).and_then(|rest| rest.iter().position(|&b| matches!(b, b' ' | b'\t' | b'<'))).map_or(line.len(), |n| at + n);
        self.spend(end - at);
        let target = trim_url_end(slice(line, at, end));
        self.found.add_link(target);
        at + target.len().max(1)
    }
}
