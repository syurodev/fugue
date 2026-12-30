//! How deep a text could nest for the Markdown view, as an upper bound from one pass over its lines. The view converts
//! and lays out what is nested by calling itself, so a few hundred quotes, list marks, stars or tags in one another
//! overflow the stack and end the app, and the text comes from a model or a tool. A text whose bound is past a cap is
//! shown as it is written. Found in FUG-496.
//!
//! No parser is asked: the bound only has to be at least the depth, and far above what a person writes.

/// Containers one line may stand in: quotes and lists. Lists overflow first: in a release build on a 2 MiB thread
/// between 100 and 150 of them, in a debug build between 25 and 50.
const CONTAINERS: usize = 32;
/// What the containers, the emphasis and the tags of one block may take of the stack together, in KiB: half of 2 MiB.
const STACK: usize = 1024;
/// Stack of one level of each, in KiB, from the depths that overflowed (release): lists 100 to 150, emphasis 300 to
/// 400, `<span>` 500 to 600.
const PER_CONTAINER: usize = 16;
const PER_EMPHASIS: usize = 6;
const PER_TAG: usize = 4;

/// Elements HTML never puts anything in. A table of contributors is full of them.
const VOID: [&str; 6] = ["br", "img", "hr", "input", "wbr", "col"];
/// HTML that runs on over blank lines.
const UNBROKEN: [&str; 6] = ["<pre", "<script", "<style", "<textarea", "<!", "<?"];

/// What one block, the lines up to a blank one, could nest.
#[derive(Default)]
struct Block {
    /// Delimiter characters that could open emphasis, and that could close it, and the runs of an odd length.
    openers: usize,
    closers: usize,
    odd: usize,
    tags: usize,
    voids: usize,
    foreign: bool,
    /// Anything that looks like a tag: a fence under it may be text of an HTML block.
    angled: bool,
}

impl Block {
    fn too_deep(&self, containers: usize) -> bool {
        // With every run even, each pair takes two characters from both sides: the bound is halved.
        let pairs = self.openers.min(self.closers);
        let levels = if self.odd == 0 { pairs / 2 } else { pairs };
        // In SVG and MathML the void names are ordinary elements and nest.
        let tags = self.tags + if self.foreign { self.voids } else { 0 };
        containers * PER_CONTAINER + levels * PER_EMPHASIS + tags * PER_TAG > STACK
    }

    /// Emphasis ends where the block's inline text does; tags are kept.
    fn end_inline(&mut self) {
        (self.openers, self.closers, self.odd) = (0, 0, 0);
    }

    fn read(&mut self, line: &str) {
        let chars: Vec<char> = line.chars().collect();
        let mut at = 0;
        while at < chars.len() {
            let c = chars[at];
            let run = 1 + chars[at + 1..].iter().take_while(|&&next| next == c).count();
            match c {
                '*' | '_' | '~' => {
                    let before = at.checked_sub(1).map(|at| chars[at]);
                    let after = chars.get(at + run).copied();
                    let word = |side: Option<char>| side.is_some_and(char::is_alphanumeric);
                    // An underscore between letters or digits neither opens nor closes.
                    if c != '_' || !(word(before) && word(after)) {
                        let held = |side: Option<char>| side.is_some_and(|side| !side.is_ascii_whitespace());
                        self.openers += if held(after) { run } else { 0 };
                        self.closers += if held(before) { run } else { 0 };
                        self.odd += run % 2;
                    }
                }
                '<' => self.tag(&chars[at + 1..]),
                _ => {}
            }
            at += if matches!(c, '*' | '_' | '~') { run } else { 1 };
        }
    }

    /// Counts the tag `rest` (after a `<`) may open.
    fn tag(&mut self, rest: &[char]) {
        self.angled |= rest.first().is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
        if !rest.first().is_some_and(char::is_ascii_alphabetic) {
            return;
        }
        let name: String = rest.iter().take_while(|c| !c.is_whitespace() && !matches!(c, '/' | '>')).collect();
        let name = name.to_ascii_lowercase();
        self.foreign |= name == "svg" || name == "math";
        if VOID.contains(&name.as_str()) {
            self.voids += 1;
        } else {
            self.tags += 1;
        }
    }
}

/// The containers a line could stand in: its quote and list marks, and one for every two columns before its text.
fn containers(line: &str) -> usize {
    let bytes = line.as_bytes();
    let spaced = |at: usize| bytes.get(at).is_none_or(|b| matches!(b, b' ' | b'\t'));
    let (mut marks, mut columns, mut digits, mut at) = (0, 0, 0, 0);
    while let Some(&byte) = bytes.get(at) {
        // A footnote's definition holds what follows it, as a mark does.
        if byte == b'[' && bytes.get(at + 1) == Some(&b'^') {
            if let Some(end) = line[at..].find("]:") {
                (marks, at, digits) = (marks + 1, at + end + 2, 0);
                continue;
            }
        }
        match byte {
            b' ' => columns += 1,
            b'\t' => columns += 4,
            b'>' => marks += 1,
            b'-' | b'*' | b'+' if spaced(at + 1) => marks += 1,
            b'.' | b')' if digits > 0 && spaced(at + 1) => marks += 1,
            b'0'..=b'9' => {}
            _ => break,
        }
        digits = if byte.is_ascii_digit() { digits + 1 } else { 0 };
        at += 1;
    }
    if marks == 0 {
        0
    } else {
        marks + columns / 2
    }
}

/// A line of one mark three times or more, spaces between: a rule, not a list.
fn rule(line: &str) -> bool {
    let text = line.trim();
    let mark = text.chars().next().filter(|c| matches!(c, '-' | '*' | '_'));
    mark.is_some_and(|mark| text.chars().all(|c| c == mark || c == ' ' || c == '\t') && text.chars().filter(|&c| c == mark).count() >= 3)
}

/// A list item with text, not indented as code: it ends the paragraph above it, and no emphasis reaches over it.
fn item(line: &str) -> bool {
    let text = line.trim_start_matches(' ');
    let marked = text.strip_prefix(['-', '*', '+']).and_then(|rest| rest.strip_prefix(' '));
    line.len() - text.len() <= 3 && marked.is_some_and(|rest| !rest.trim().is_empty())
}

/// The mark and length of a fence that starts at the first column: no list or quote holds such a line.
fn fence(line: &str) -> Option<(char, usize)> {
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = line.chars().take_while(|&c| c == mark).count();
    let info = &line[length..];
    (length >= 3 && (mark == '~' || !info.contains('`'))).then_some((mark, length))
}

/// True if `source` could nest further than the view can draw.
pub(crate) fn too_deep(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let unbroken = UNBROKEN.iter().any(|start| lower.contains(start));
    // HTML that runs over blank lines, and math, may take a fence for their text, so then none is skipped.
    let skips = !unbroken && !source.contains("$$");
    let mut block = Block::default();
    // Lists nest over blank lines, so the deepest line so far stands for every block under it.
    let mut deepest = 0;
    let mut open_fence: Option<(char, usize)> = None;
    // A lone carriage return ends a line too.
    for line in source.split('\n').flat_map(|line| line.strip_suffix('\r').unwrap_or(line).split('\r')) {
        if let Some((mark, length)) = open_fence {
            // Nothing inside a fence nests.
            let close = line.trim_start_matches(' ');
            let held = close.chars().take_while(|&c| c == mark).count();
            if line.len() - close.len() <= 3 && held >= length && close[held..].trim().is_empty() {
                open_fence = None;
            }
            continue;
        }
        if let Some((mark, length)) = fence(line).filter(|_| skips && !block.angled) {
            open_fence = Some((mark, length));
            continue;
        }
        if line.trim().is_empty() {
            let tags = (block.tags, block.voids, block.foreign, block.angled);
            block = Block::default();
            if unbroken {
                (block.tags, block.voids, block.foreign, block.angled) = tags;
            }
            continue;
        }
        if !rule(line) {
            deepest = deepest.max(containers(line));
        }
        // Under a tag the line may be text of an HTML block, where a list mark ends nothing.
        if !block.angled && !unbroken && item(line) {
            block.end_inline();
        }
        block.read(line);
        if deepest > CONTAINERS || block.too_deep(deepest) {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "nesting_tests.rs"]
mod tests;
