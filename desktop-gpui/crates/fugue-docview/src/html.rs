//! Which HTML of a text the view may be given (FUG-496). The view parses a piece of HTML, writes it out again, parses
//! that and draws it by calling itself for each element. It writes the text of `script` and `style` out as it is, so
//! that text can come back as elements, and it leaves out ends that only a well-formed tree can do without, so elements
//! can nest that did not. So two things are asked of each piece the parser of Markdown calls HTML, and nothing about
//! its tree: one with more than one tag holds plain names only, none of which writes its text out as it is, and a
//! block holds no more tags than the view can draw however they nest. A piece with one tag can have `script` or
//! `style` around its text only as that tag, whose text is never decoded, so it reads back as it was.

use markdown::mdast::Node;

/// The most tags of one block of HTML that the view is given.
pub(crate) const TAGS: usize = 32;
/// Elements that hold nothing, in HTML.
const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "source", "track", "wbr"];
/// The elements the view draws, none of which writes its text out as it is.
const PLAIN: [&str; 57] = [
    "a",
    "b",
    "blockquote",
    "br",
    "caption",
    "center",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "picture",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "source",
    "span",
    "strike",
    "strong",
    "sub",
    "sup",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
];

/// What follows each `<` that starts or ends a tag.
fn named(text: &str) -> impl Iterator<Item = &str> {
    let after = text.split('<').skip(1).map(|rest| rest.strip_prefix('/').unwrap_or(rest));
    after.filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// Whether every tag of `text` is of a plain element.
pub(crate) fn plain(text: &str) -> bool {
    named(text).all(|rest| {
        let name = rest.split([' ', '\t', '\n', '\r', '\x0c', '/', '>']).next().unwrap_or_default();
        PLAIN.iter().any(|one| name.eq_ignore_ascii_case(one))
    })
}

/// Elements whose text is read in a way of its own, by one parse or the other. None stands in ordinary prose.
const RAW: [&str; 13] =
    ["script", "style", "xmp", "iframe", "noembed", "noframes", "noscript", "plaintext", "textarea", "title", "svg", "math", "template"];

/// Whether the view could be given one of `RAW` among other elements by `text`, wherever in it they stand: it writes
/// the text of some out as it is, where it can come back as elements.
pub(crate) fn may_be_raw(text: &str) -> bool {
    several(text)
        && named(text).any(|rest| {
            let name = rest.split([' ', '\t', '\n', '\r', '\x0c', '/', '>']).next().unwrap_or_default();
            RAW.iter().any(|raw| name.eq_ignore_ascii_case(raw))
        })
}

/// Whether more than one tag starts in `text`.
fn several(text: &str) -> bool {
    text.split('<').skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic())).nth(1).is_some()
}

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

/// Whether the view may not be given the piece of HTML `html`. One with a single tag stays as it was, so that `<T>` in
/// a line of text does. A tag in a line of text is read alone, and the view joins pairs no deeper than it draws, so
/// only a block has its tags counted.
pub(crate) fn refused(html: &str, block: bool) -> bool {
    several(html) && !plain(html) || block && tags(html) > TAGS
}

/// Whether HTML in the tree is one the view may not be given.
pub(crate) fn crowded(root: &Node) -> bool {
    let mut stack = vec![(root, true)];
    while let Some((node, block)) = stack.pop() {
        if matches!(node, Node::Html(html) if refused(&html.value, block)) {
            return true;
        }
        let block = block && !matches!(node, Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_));
        stack.extend(node.children().into_iter().flatten().map(|child| (child, block)));
    }
    false
}
