//! How deep the HTML of a text nests (FUG-496). The view draws a block of HTML by calling itself for each element, so
//! the depth is read from the tree of the parser the view reads it with. Tags alone say nothing of it: a table of
//! twenty cells has many and is shallow.

use std::rc::Rc;

use html5ever::tendril::TendrilSink;
use html5ever::{parse_document, ParseOpts};
use markdown::mdast::Node;
use markup5ever_rcdom::{NodeData, RcDom};

/// Elements inside one another. A release build on 512 KiB of stack first overflows at 31 nested tables (124
/// elements), 31 `ul`/`li` pairs (62), 101 `span` and 375 `div`: the lowest is about twice this.
pub(crate) const HTML_DEPTH: usize = 32;
/// Tags that start in one piece of HTML, over which it is not read: the parser of HTML repeats open formatting tags in
/// each block after them, so its tree grows with the square of this.
const MANY_TAGS: usize = 2048;
/// Elements that hold nothing, in HTML.
const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "source", "track", "wbr"];

/// The tags that start in `html`, comments and attributes counted with them. Those that hold nothing are left out,
/// unless the text holds `svg` or `math`, inside which they can.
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

/// Whether the elements of `html` nest deeper than the view draws.
fn nests(html: &str) -> bool {
    let found = tags(html);
    if found > MANY_TAGS {
        return true;
    }
    // An element is implied at most twice for a tag (`tbody` and `tr` for a cell), so few tags need no reading.
    if found <= HTML_DEPTH / 3 {
        return false;
    }
    let parser = parse_document(RcDom::default(), ParseOpts::default());
    let Ok(dom) = parser.from_utf8().read_from(&mut html.as_bytes()) else { return true };
    // The tree is walked by a list of its own. Above the first element written stand the document, `html` and `body`.
    let mut stack = vec![(Rc::clone(&dom.document), 0_usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > HTML_DEPTH + 2 && matches!(node.data, NodeData::Element { .. }) {
            return true;
        }
        stack.extend(node.children.borrow().iter().map(|child| (Rc::clone(child), depth + 1)));
    }
    false
}

/// Whether HTML in the tree nests deeper than the view can draw where it reads it together: a block of HTML on its
/// own, and all the tags of one run of text, since it pairs an opening tag with its close and draws one inside another.
pub(crate) fn crowded(root: &Node) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let found = match node {
            Node::Html(html) => nests(&html.value),
            Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_) => nests(&inline_html(node)),
            _ => {
                stack.extend(node.children().into_iter().flatten());
                false
            }
        };
        if found {
            return true;
        }
    }
    false
}

/// All the tags of one run of text, in the order written.
fn inline_html(run: &Node) -> String {
    let (mut stack, mut found) = (vec![run], String::new());
    while let Some(node) = stack.pop() {
        if let Node::Html(html) = node {
            found.push_str(&html.value);
        }
        stack.extend(node.children().into_iter().flatten().rev());
    }
    found
}
