//! How deep a document's own tree goes (FUG-496). The view converts and lays out what is nested by calling itself, so
//! a document nested deeper than anything a person writes is shown as its source. The depth is read from the tree of
//! the parser the view uses, and from the tags of each piece of HTML, which the view reads one at a time.
//!
//! A whole document is read on a thread of its own (`pieces`); each part of it is asked about again (`drawable`, from
//! `parts`), since cut out and read alone it need not read as it did in place. The text of a message is drawn while it
//! grows, so it is counted first (`counted`) and only a text the counts cannot pass is read, with the same `drawable`.

use markdown::mdast::Node;
use markdown::ParseOptions;

// The caps come from a release build on a thread of 512 KiB, the smallest the Kit reads on (macOS; 2 MiB on Linux).
// The first overflows there: 31 nested lists, 77 quotes, and in HTML 31 `ul`/`li` pairs, the lowest of the kinds
// measured (`span` 101, `div` 375). Each cap is about half of that.
/// Nodes inside one another: room for some fourteen lists or thirty quotes.
const DEPTH: usize = 30;
/// Tags that start in one block of HTML, or in one run of text.
pub(crate) const TAGS: usize = 32;
/// Quotes and list items opened on one line. The parser takes time that grows with their square: 53 s for a line of
/// 32 KiB of them, so such a text is refused before it is read.
const CONTAINERS: usize = 100;
/// `[` in the text of a message. The parser takes time that grows with their square: half a second for 32 KiB of them
/// in a release build, and the view half a minute for 64 KiB in a debug one. An answer full of links has hundreds.
const BRACKETS: usize = 4096;
/// Emphasis that can open inside the brackets of one block. The view draws emphasis in the words of a link or an image by
/// calling itself: a debug build on 512 KiB of stack draws 800 inside one another and not 1600. Elsewhere it has no end.
const EMPHASIS: usize = 400;
/// The longest text of a message that is read to be asked about, since that is done while it is drawn.
const ASKED: usize = 32 * 1024;
/// Elements that hold nothing, in HTML.
const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "source", "track", "wbr"];

/// No HTML reader nests deeper than the tags that start in its text, comments and attributes counted with them. Those
/// that hold nothing are left out, unless the text holds `svg` or `math`, inside which they can.
pub(crate) fn tags(html: &str) -> usize {
    let foreign = html.to_ascii_lowercase();
    let foreign = foreign.contains("<svg") || foreign.contains("<math");
    let started = html.split('<').skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic()));
    let holds = |rest: &str| {
        let name = rest.split([' ', '\t', '\n', '\r', '\x0c', '/', '>']).next().unwrap_or_default();
        foreign || !VOID.iter().any(|void| name.eq_ignore_ascii_case(void))
    };
    started.filter(|rest| holds(rest)).count()
}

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

/// Whether HTML in the tree has more tags than the view can draw where it reads them together: a block of HTML on its
/// own, and all the tags of one run of text, since it pairs an opening tag with its close and draws one inside another.
fn crowded(root: &Node) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let found = match node {
            Node::Html(html) => tags(&html.value),
            Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_) => inline_tags(node),
            _ => {
                stack.extend(node.children().into_iter().flatten());
                0
            }
        };
        if found > TAGS {
            return true;
        }
    }
    false
}

/// The tags of all the HTML in one run of text.
fn inline_tags(run: &Node) -> usize {
    let (mut stack, mut found) = (vec![run], 0);
    while let Some(node) = stack.pop() {
        if let Node::Html(html) = node {
            found += tags(&html.value);
        }
        stack.extend(node.children().into_iter().flatten());
    }
    found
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

/// What plain counts say about the text of a message: `Some(false)` it is not given to the view, `Some(true)` it is,
/// `None` the parser has to say (`drawable`).
pub(crate) fn counted(source: &str) -> Option<bool> {
    let most = lines(source).map(containers).max().unwrap_or(0);
    if most > CONTAINERS || source.bytes().filter(|&byte| byte == b'[').count() > BRACKETS {
        return Some(false);
    }
    let (tagged, opened) = crowding(source);
    // The words of an image are one string to the parser, so no tree says how deep they are: the count decides.
    if opened > EMPHASIS {
        return Some(false);
    }
    if tagged <= TAGS {
        return Some(true);
    }
    // So many containers on a line are deeper than the view draws as lists, and the parser is slow on them.
    (most > DEPTH / 2 || source.len() > ASKED).then_some(false)
}

/// The most tags of one block, and the most emphasis that can open inside its brackets. Both are over what the parser
/// would find, never under.
fn crowding(source: &str) -> (usize, usize) {
    // These blocks of HTML go on over empty lines, so their tags are counted over the whole text.
    let long = source.match_indices('<').any(|(at, _)| {
        let rest = source.as_bytes().get(at + 1..).unwrap_or_default();
        let named = |name: &str| rest.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name.as_bytes()));
        ["pre", "script", "style", "textarea", "!", "?"].into_iter().any(named)
    });
    let (mut tags, mut most, mut emphasis, mut open) = (0, 0, 0, Brackets::default());
    // A CRLF is one end of a line here: read as two, it would end every block.
    for line in source.split('\n').flat_map(|line| line.strip_suffix('\r').unwrap_or(line).split('\r')) {
        if line.trim_matches([' ', '\t']).is_empty() {
            open = Brackets::default();
            if !long {
                tags = 0;
            }
        }
        tags += line.split('<').skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic())).count();
        most = most.max(tags);
        emphasis = emphasis.max(open.read(line));
    }
    (most, emphasis)
}

/// The brackets a block has open, which the words of a link or an image stand between.
#[derive(Default)]
struct Brackets {
    open: usize,
    /// A code span, an escape or HTML stood between them, so a `]` may close nothing: none is believed any more.
    unsure: bool,
    /// The `*`, `_` and `~` that can open emphasis since the outermost one opened.
    opened: usize,
}

impl Brackets {
    /// Reads one more line; the most `opened` was on it.
    fn read(&mut self, line: &str) -> usize {
        let mut most = self.opened;
        if self.open == 0 && !line.contains('[') {
            return most;
        }
        // By bytes: every mark is ASCII, and no byte of a longer character is one.
        let (bytes, mut at) = (line.as_bytes(), 0);
        while let Some(&mark) = bytes.get(at) {
            let mut run = 1;
            match mark {
                b'[' => self.open += 1,
                b']' if !self.unsure && self.open > 0 => {
                    self.open -= 1;
                    if self.open == 0 {
                        self.opened = 0;
                    }
                }
                b'`' | b'\\' | b'<' if self.open > 0 => self.unsure = true,
                b'*' | b'_' | b'~' if self.open > 0 => {
                    run = bytes.get(at..).unwrap_or_default().iter().take_while(|&&byte| byte == mark).count();
                    let next = line.get(at + run..).and_then(|after| after.chars().next());
                    // Before a blank nothing opens, and `_` between two letters or digits is part of a name.
                    let before = || line.get(..at).and_then(|before| before.chars().next_back());
                    let inside = || mark == b'_' && before().is_some_and(char::is_alphanumeric) && next.is_some_and(char::is_alphanumeric);
                    if next.is_some_and(|c| !c.is_whitespace()) && !inside() {
                        self.opened += run;
                        most = most.max(self.opened);
                    }
                }
                _ => {}
            }
            at += run;
        }
        most
    }
}

/// The tree of `source` as the view draws it: no one here claims math, so the view reads each span of it again, alone,
/// as prose, and puts what it finds in the span's place. `None` when a parse is refused.
fn as_drawn(source: &str) -> Option<Node> {
    let mut root = parse(source, true)?;
    let mut refused = false;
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
    tags(source) > TAGS && (found(as_drawn(source)) || source.contains('$') && found(parse(source, false)))
}

/// Whether the view can draw `source`, read alone.
pub(crate) fn drawable(source: &str) -> bool {
    !crowded_text(source) && tree(source).map(dismantle).is_some()
}

/// A text the view cannot draw, as a code block of what is written, with why above it.
pub(crate) fn written(source: &str) -> String {
    let longest = source.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("*This is too complex to draw: shown as written.*\n\n{fence}\n{source}\n{fence}")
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
            let found = deep(&root);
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
    use super::{containers, drawable, parse, tags, CONTAINERS, PARSES};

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
