//! How deep a document's own tree goes (FUG-496). The view converts and lays out what is nested by calling itself, so
//! a document nested deeper than anything a person writes is shown as its source. The depth is read from the tree of
//! the parser the view uses, and from the tags of each piece of HTML, which the view reads one at a time.
//!
//! A whole document is read on a thread of its own (`pieces`); each part of it is asked about again (`drawable`, from
//! `parts`), since cut out and read alone it need not read as it did in place. The text of a message is drawn while it
//! grows, so it is counted first (`counted`) and only a text the counts cannot pass is read, with the same `drawable`.

use markdown::mdast::Node;
use markdown::ParseOptions;

use crate::html::{crowded, tags, HTML_DEPTH};

// The caps come from a release build on a thread of 512 KiB, the smallest the Kit reads on (macOS; 2 MiB on Linux).
// The first overflows there: 31 nested lists, 77 quotes, and in HTML 31 `ul`/`li` pairs, the lowest of the kinds
// measured (`span` 101, `div` 375). Each cap is about half of that.
/// Nodes inside one another: room for some fourteen lists or thirty quotes.
const DEPTH: usize = 30;
/// Tags that start in one block of text, over which it is asked about.
const TAGS: usize = 32;
/// Quotes and list items opened on one line. The parser takes time that grows with their square: 53 s for a line of
/// 32 KiB of them, so such a text is refused before it is read.
const CONTAINERS: usize = 100;
/// `[` in the text of a message. The parser takes time that grows with their square: half a second for 32 KiB of them
/// in a release build, and the view half a minute for 64 KiB in a debug one. An answer full of links has hundreds.
const BRACKETS: usize = 4096;
/// Emphasis marks (`*`, `_`, `~`) in a block that has a `[`, over which the text is asked about, and the most an image
/// may hold. The view draws emphasis in the words of a link or an image by calling itself: a debug build on 512 KiB of
/// stack draws 800 levels and not 1600. A level takes two marks, so this many make 200 at most.
pub(crate) const EMPHASIS: usize = 400;
/// The longest text of a message that is read to be asked about: the worst of this size take the parser 1 to 3 s.
const ASKED: usize = 64 * 1024;
/// Whether a tree is deeper than the view can draw. Walked by a list of its own, never by calling itself.
pub(crate) fn deep(root: &Node) -> bool {
    let mut stack = vec![(root, 0_usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > DEPTH {
            return true;
        }
        stack.extend(node.children().into_iter().flatten().map(|child| (child, depth + 1)));
    }
    false
}

/// The lines of `source`, a bare carriage return ending one as the parser has it. A CRLF leaves an empty one between.
fn lines(source: &str) -> impl Iterator<Item = &str> {
    source.split(['\n', '\r'])
}

/// Where the line that holds the byte `at` starts.
pub(crate) fn line_start(source: &str, at: usize) -> usize {
    source.get(..at).and_then(|before| before.rfind(['\n', '\r'])).map_or(0, |end| end + 1)
}

/// How many quotes and list items the start of `line` opens, as far as `CONTAINERS` matters.
fn containers(line: &str) -> usize {
    let mut rest = line.trim_start_matches([' ', '\t']);
    let mut opened = 0;
    while opened <= CONTAINERS {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let after = if let Some(after) = rest.strip_prefix('>') {
            after
        } else {
            let marker = match digits {
                0 => rest.strip_prefix(['-', '*', '+']),
                1..=9 => rest.get(digits..).and_then(|rest| rest.strip_prefix(['.', ')'])),
                _ => None,
            };
            let footnote = || rest.strip_prefix("[^").and_then(|rest| rest.split_once("]:")).map(|(_, after)| after);
            match marker.filter(|after| after.is_empty() || after.starts_with([' ', '\t'])).or_else(footnote) {
                Some(after) => after,
                None => break,
            }
        };
        opened += 1;
        rest = after.trim_start_matches([' ', '\t']);
    }
    opened
}

/// The most containers any line of `source` opens, as far as `CONTAINERS` matters.
pub(crate) fn most_containers(source: &str) -> usize {
    lines(source).map(containers).max().unwrap_or(0)
}

/// Whether an HTML block that goes on over empty lines starts on `line`. Each starts a line, behind the marks of the
/// containers it is in at most.
fn long_html(line: &str) -> bool {
    let mut rest = line.trim_start_matches([' ', '\t']);
    loop {
        let footnote = rest.strip_prefix("[^").and_then(|rest| rest.split_once("]:")).map(|(_, after)| after);
        let marks = |c: char| matches!(c, ' ' | '\t' | '>' | '-' | '*' | '+' | '.' | ')') || c.is_ascii_digit();
        let after = footnote.unwrap_or(rest).trim_start_matches(marks);
        if after == rest {
            break;
        }
        rest = after;
    }
    let Some(rest) = rest.strip_prefix('<').map(str::as_bytes) else { return false };
    let named = |name: &str| rest.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name.as_bytes()));
    ["pre", "script", "style", "textarea", "!", "?"].into_iter().any(named)
}

/// What plain counts say about the text of a message: `Some(false)` it is not given to the view, `Some(true)` it is,
/// `None` the parser has to say (`drawable`).
pub(crate) fn counted(source: &str) -> Option<bool> {
    let most = most_containers(source);
    if most > CONTAINERS || source.bytes().filter(|&byte| byte == b'[').count() > BRACKETS {
        return Some(false);
    }
    let (tagged, marked) = crowding(source);
    if tagged <= TAGS && !marked {
        return Some(true);
    }
    // So many containers on a line are deeper than the view draws as lists, and the parser is slow on them.
    (most > DEPTH / 2 || source.len() > ASKED).then_some(false)
}

/// The emphasis marks of `text`, wherever they stand.
pub(crate) fn marks(text: &str) -> usize {
    text.bytes().filter(|byte| matches!(byte, b'*' | b'_' | b'~')).count()
}

/// The most tags of one block, all of them from where a long HTML block starts, and whether a block has a `[` and more than `EMPHASIS` marks. A block ends at an empty
/// line only, which no run of text crosses: nothing here says what a bracket or a mark is to the parser.
fn crowding(source: &str) -> (usize, bool) {
    let (mut long, mut tags, mut most, mut emphasis, mut bracket, mut marked) = (false, 0, 0, 0, false, false);
    // A CRLF is one end of a line here: read as two, it would end every block.
    for line in source.split('\n').flat_map(|line| line.strip_suffix('\r').unwrap_or(line).split('\r')) {
        if line.trim_matches([' ', '\t']).is_empty() {
            (emphasis, bracket) = (0, false);
            if !long {
                tags = 0;
            }
        }
        long |= long_html(line);
        tags += line.split('<').skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic())).count();
        most = most.max(tags);
        bracket |= line.contains('[');
        emphasis += marks(line);
        marked |= bracket && emphasis > EMPHASIS;
    }
    (most, marked)
}

/// Whether an image in the tree of `source` holds more emphasis than the view can draw. Its words are one string in the
/// tree, so no depth says it: the marks of all it was written as are counted.
fn marked_image(root: &Node, source: &str) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if matches!(node, Node::Image(_) | Node::ImageReference(_)) {
            let written = node.position().and_then(|p| source.get(p.start.offset..p.end.offset));
            if marks(written.unwrap_or(source)) > EMPHASIS {
                return true;
            }
        }
        stack.extend(node.children().into_iter().flatten());
    }
    false
}

/// The tree of `source` as the view draws it: no one here claims math, so the view reads each span of it again, alone,
/// as prose, and puts what it finds in the span's place. `None` when a parse is refused.
fn as_drawn(source: &str) -> Option<Node> {
    let mut root = parse(source, true)?;
    // Before the spans of math are replaced: what comes out of one has its place in the span, not in `source`.
    let mut refused = marked_image(&root, source);
    let mut stack = vec![&mut root];
    while let Some(node) = stack.pop() {
        let Some(children) = node.children_mut() else { continue };
        let mut at = 0;
        while at < children.len() {
            let span = match children.get(at) {
                Some(Node::InlineMath(math)) => math.position.as_ref().and_then(|p| source.get(p.start.offset..p.end.offset)),
                _ => None,
            };
            let Some(span) = span else {
                at += 1;
                continue;
            };
            let Some(mut alone) = parse(span, false) else {
                refused = true;
                break;
            };
            refused |= marked_image(&alone, span);
            match alone.children_mut().map(Vec::as_mut_slice) {
                Some([Node::Paragraph(paragraph)]) => {
                    let found = std::mem::take(&mut paragraph.children);
                    let count = found.len();
                    children.splice(at..=at, found);
                    at += count;
                }
                _ => at += 1,
            }
            dismantle(alone);
        }
        stack.extend(children.iter_mut());
    }
    if refused {
        dismantle(root);
        return None;
    }
    Some(root)
}

/// Whether HTML of the text has too many tags, as it is drawn or read as prose throughout.
pub(crate) fn crowded_text(source: &str) -> bool {
    let found = |root: Option<Node>| {
        root.is_some_and(|root| {
            let found = crowded(&root);
            dismantle(root);
            found
        })
    };
    tags(source) > HTML_DEPTH / 3 && (found(as_drawn(source)) || source.contains('$') && found(parse(source, false)))
}

/// Whether the view can draw `source`, read alone.
pub(crate) fn drawable(source: &str) -> bool {
    !crowded_text(source) && tree(source).map(dismantle).is_some()
}

/// A text the view cannot draw, as a code block of what is written, with why above it.
pub(crate) fn written(source: &str) -> String {
    format!("*This is too complex to draw: shown as written.*\n\n{}", fenced(source))
}

/// `source` as a code block of what is written.
pub(crate) fn fenced(source: &str) -> String {
    let longest = source.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}\n{source}\n{fence}")
}

/// Takes a tree apart without calling itself, as a deep one would be dropped.
pub(crate) fn dismantle(mut root: Node) {
    let mut stack: Vec<Node> = root.children_mut().map(std::mem::take).unwrap_or_default();
    while let Some(mut node) = stack.pop() {
        stack.extend(node.children_mut().map(std::mem::take).unwrap_or_default());
    }
}

#[cfg(test)]
thread_local!(pub(crate) static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// The tree of `source` as the view reads it, with its math or as prose; `None` when the parser refuses it.
pub(crate) fn parse(source: &str, math: bool) -> Option<Node> {
    if lines(source).any(|line| containers(line) > CONTAINERS) {
        return None;
    }
    #[cfg(test)]
    PARSES.set(PARSES.get() + 1);
    let mut options = ParseOptions::gfm();
    (options.constructs.math_text, options.constructs.math_flow) = (math, math);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| markdown::to_mdast(source, &options))).ok()?.ok()
}

/// The tree of a text the view can draw, as the view draws it. A block of math is shown as code, and yet a text with
/// math must be shallow read as prose too: not every part of it is sure to be read with math.
pub(crate) fn tree(source: &str) -> Option<Node> {
    let root = as_drawn(source)?;
    let prose_deep = || {
        parse(source, false).is_some_and(|root| {
            let found = deep(&root) || marked_image(&root, source);
            dismantle(root);
            found
        })
    };
    if deep(&root) || source.contains('$') && prose_deep() {
        dismantle(root);
        return None;
    }
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::{containers, drawable, parse, CONTAINERS, PARSES};
    use crate::html::tags;

    #[test]
    fn tags_of_one_run_of_text_count_together() {
        for (start, end) in [("a ", ""), ("# a ", ""), ("| ", " |\n|---|\n"), ("*a ", "*")] {
            assert!(!drawable(&format!("{start}{}x{}{end}", "<b>".repeat(40), "</b>".repeat(40))), "{start}");
        }
        assert!(drawable(&"- runs <file> here\n".repeat(40)));
        // A span of math no one claims is read again as prose, and its tags come out of the code span in it.
        assert!(!drawable(&format!("a $`{}x{}$`", "<b>".repeat(40), "</b>".repeat(40))));
    }

    #[test]
    fn a_line_that_opens_too_many_containers_is_not_parsed() {
        for unit in ["> ", ">", "2. ", "- ", "1) ", "[^a]: "] {
            PARSES.set(0);
            assert!(parse(&format!("a\n\n{}x\n", unit.repeat(CONTAINERS + 1)), true).is_none(), "{unit}");
            assert_eq!(PARSES.get(), 0, "{unit}");
            assert_eq!(containers(&format!("{}x", unit.repeat(CONTAINERS))), CONTAINERS, "{unit}");
        }
        assert_eq!(containers("2026. was a year, 3.5 > 2"), 1);
        assert_eq!(containers("**bold** -1"), 0);
    }

    #[test]
    fn every_tag_that_starts_counts_wherever_it_stands() {
        // Texts a reader nests although a close, a comment or a quote seems to say otherwise.
        for unit in ["<div =\">", "<!-- a --!><div>", "<select><iframe></select><div>", "<x_></x><div>", "<div/>", "<br-x>"] {
            assert!(tags(&unit.repeat(40)) >= 40, "{unit}");
        }
        assert_eq!(tags("a < b, 1<2, </p> and <br><IMG src=x/> <brx>"), 1);
        assert_eq!(tags("<svg><br><img>"), 3);
    }
}
