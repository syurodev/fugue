//! A bound on how deep a text may nest before the Markdown view reads it (FUG-496). The view converts and lays out what
//! is nested by calling itself, so a few hundred `>`, `- ` or `*` in a row overflow the stack and end the app, and the
//! text comes from a model or a file. A text nested deeper than anything a person writes is shown as it is written;
//! every other text reaches the view byte for byte.
//!
//! A scan that cannot undercount lets almost every text through. What it stops is measured on the tree of the parser
//! the view itself uses, so that nothing a person writes is taken for nesting.

use std::borrow::Cow;

use markdown::mdast::Node;
use markdown::ParseOptions;

/// Nodes inside one another: room for some twenty lists or forty quotes.
const DEPTH: usize = 40;
/// Tags inside one another.
const TAGS: usize = 32;
/// Past these a text is not even parsed: the parser is slow on them, and no one writes them.
const HOSTILE_LINE: usize = 256;
const HOSTILE_BLOCK: usize = 8192;

/// The most containers one line can open, and the most inline openers one block (up to a blank line) holds. Both are
/// at least what the parser can nest, whatever it takes the text to be.
fn bounds(source: &str) -> (usize, usize) {
    let (mut line_most, mut block_most, mut block) = (0, 0, 0);
    for line in source.lines() {
        let rest = line.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            block = 0;
            continue;
        }
        // Lists also nest by indentation alone, two columns a level at the least; a tab is four.
        let indent: usize = line.bytes().take(line.len() - rest.len()).map(|b| if b == b'\t' { 4 } else { 1 }).sum();
        let mut bytes = rest.bytes().peekable();
        let (mut markers, mut digits) = (0, false);
        while let Some(b) = bytes.next() {
            let space = matches!(bytes.peek(), None | Some(b' ' | b'\t'));
            match b {
                b'>' => markers += 1,
                b'-' | b'*' | b'+' if space => markers += 1,
                b'.' | b')' if digits && space => markers += 1,
                b'0'..=b'9' | b' ' | b'\t' => {}
                _ => break,
            }
            digits = b.is_ascii_digit();
        }
        let deep = if markers > 0 { markers + indent / 2 } else { 0 };
        line_most = line_most.max(deep);
        block += line.bytes().filter(|b| matches!(b, b'*' | b'_' | b'~' | b'[' | b'<')).count();
        block_most = block_most.max(block);
    }
    (line_most, block_most)
}

/// The name of the tag `rest` (after `<`) starts, and whether it closes one.
fn tag(rest: &str) -> Option<(bool, &str, &str)> {
    let (close, rest) = rest.strip_prefix('/').map_or((false, rest), |rest| (true, rest));
    let length = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(rest.len());
    let (name, after) = rest.split_at(length);
    name.starts_with(|c: char| c.is_ascii_alphabetic()).then_some((close, name, after))
}

/// Feeds the tags of one piece of HTML to `open`; returns the most that were open at once.
fn tags(html: &str, open: &mut Vec<String>) -> usize {
    const VOID: [&str; 14] =
        ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
    // These end the one before them, so a row of them does not nest.
    const SIBLING: [&str; 8] = ["li", "p", "tr", "td", "th", "dt", "dd", "option"];
    let mut most = open.len();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let Some((close, name, after)) = tag(rest) else { continue };
        let name = name.to_ascii_lowercase();
        let empty = after.find('>').is_some_and(|end| after[..end].ends_with('/'));
        if close {
            // Only a close that matches an open tag takes one away.
            if let Some(held) = open.iter().rposition(|held| *held == name) {
                open.truncate(held);
            }
        } else if !empty && !VOID.contains(&name.as_str()) {
            if SIBLING.contains(&name.as_str()) && open.last() == Some(&name) {
                open.pop();
            }
            open.push(name);
            most = most.max(open.len());
        }
    }
    most
}

/// Whether the tree of `source` is deeper than the view can draw.
fn too_deep(source: &str, options: &ParseOptions) -> bool {
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| markdown::to_mdast(source, options)));
    // The view shows as written what its parser refuses.
    let Ok(Ok(mut root)) = parsed else { return false };
    let mut deep = false;
    // A tree is walked and taken apart by a list of its own: a deep one must not be dropped by calling itself.
    let mut stack: Vec<(Node, usize)> = Vec::new();
    let mut blocks: Vec<Node> = root.children_mut().map(std::mem::take).unwrap_or_default();
    blocks.reverse();
    while let Some(block) = blocks.pop() {
        let mut open = Vec::new();
        stack.push((block, 1));
        while let Some((mut node, depth)) = stack.pop() {
            deep |= depth > DEPTH;
            if let Node::Html(html) = &node {
                deep |= tags(&html.value, &mut open) > TAGS;
            }
            if let Some(children) = node.children_mut() {
                // In order, so that a close follows its open.
                stack.extend(std::mem::take(children).into_iter().rev().map(|child| (child, depth + 1)));
            }
        }
    }
    deep
}

fn measure(source: &str) -> bool {
    let (line, block) = bounds(source);
    if line > HOSTILE_LINE || block > HOSTILE_BLOCK {
        return true;
    }
    // The view reads math, and reads again as prose what no one claims of it: both readings must be shallow.
    let mut math = ParseOptions::gfm();
    (math.constructs.math_text, math.constructs.math_flow) = (true, true);
    too_deep(source, &ParseOptions::gfm()) || too_deep(source, &math)
}

/// `source` as a block of code: its own fences cannot end it.
fn as_written(source: &str) -> String {
    let (mut most, mut run) = (2, 0);
    for c in source.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        most = most.max(run);
    }
    let fence = "`".repeat(most + 1);
    let end = if source.ends_with('\n') { "" } else { "\n" };
    format!("{fence}text\n{source}{end}{fence}\n")
}

/// `source`, or, when it nests deeper than the view can draw, the whole of it shown as written. Asked once per source
/// (`md_blocks`, `pieces`), never once a frame.
pub fn tame(source: &str) -> Cow<'_, str> {
    let (line, block) = bounds(source);
    // No deeper than the view can draw, whatever the parser makes of it.
    let deep = (line > DEPTH / 4 || block > TAGS / 2) && measure(source);
    match deep {
        true => Cow::Owned(as_written(source)),
        false => Cow::Borrowed(source),
    }
}

#[cfg(test)]
#[path = "nesting_tests.rs"]
mod tests;
