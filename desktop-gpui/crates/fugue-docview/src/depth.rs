//! How deep a document's own tree goes (FUG-496). The view converts and lays out what is nested by calling itself, so
//! a document nested deeper than anything a person writes is shown as its source. The depth is read from the tree of
//! the parser the view uses, and from the tags of each piece of HTML, which the view reads one at a time.
//!
//! Only for documents, on a thread of their own (`pieces`): messages have their own cap.

use markdown::mdast::Node;
use markdown::ParseOptions;

/// Nodes inside one another: room for some twenty lists or forty quotes.
const DEPTH: usize = 40;
/// Tags inside one another in one piece of HTML.
const TAGS: usize = 32;

/// The name of the tag `rest` (after `<` or `</`) starts, and what follows the name.
fn tag(rest: &str) -> Option<(String, &str)> {
    let length = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(rest.len());
    let (name, after) = rest.split_at(length);
    name.starts_with(|c: char| c.is_ascii_alphabetic()).then(|| (name.to_ascii_lowercase(), after))
}

/// What follows the tag whose attributes `rest` starts with, and whether it ended in `/>`. A `>` between quotes ends
/// nothing.
fn past(rest: &str) -> (&str, bool) {
    let (mut quote, mut before) = (None, ' ');
    for (at, c) in rest.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'') && before == '=' => quote = Some(c),
            None if c == '>' => return (rest.get(at + 1..).unwrap_or_default(), before == '/'),
            None => {}
        }
        if !c.is_ascii_whitespace() {
            before = c;
        }
    }
    ("", false)
}

/// The most tags `html` has open at once, never fewer than an HTML reader would: an end tag takes away only what a
/// reader would surely close.
fn tags(html: &str) -> usize {
    const VOID: [&str; 14] =
        ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
    // These end by themselves: before one of their own kind, and before what holds them closes.
    const IMPLIED: [&str; 8] = ["li", "p", "tr", "td", "th", "dt", "dd", "option"];
    // What is in these is text.
    const RAW: [&str; 7] = ["textarea", "title", "style", "script", "xmp", "iframe", "noembed"];
    let (mut open, mut most): (Vec<String>, usize) = (Vec::new(), 0);
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            let short = comment.strip_prefix('>').or_else(|| comment.strip_prefix("->"));
            rest = short.unwrap_or_else(|| comment.find("-->").map_or("", |end| &comment[end + 3..]));
            continue;
        }
        if rest.starts_with(['!', '?']) {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
            continue;
        }
        let close = rest.starts_with('/');
        let Some((name, after)) = tag(&rest[usize::from(close)..]) else { continue };
        let (next, closed) = past(after);
        rest = next;
        // A drawing has its own rules: nothing ends by itself there, and `/>` closes.
        let drawing = open.iter().any(|held| held == "svg" || held == "math");
        if close {
            let found = open.iter().rposition(|held| *held == name || drawing || !IMPLIED.contains(&held.as_str()));
            if let Some(at) = found.filter(|at| open.get(*at) == Some(&name)) {
                open.truncate(at);
            }
        } else if !VOID.contains(&name.as_str()) && !(closed && (drawing || name == "svg" || name == "math")) {
            if !drawing && IMPLIED.contains(&name.as_str()) && open.last() == Some(&name) {
                open.pop();
            }
            if !drawing && RAW.contains(&name.as_str()) {
                let end = format!("</{name}");
                // Lower case of ASCII keeps every byte in its place.
                rest = rest.to_ascii_lowercase().find(&end).and_then(|at| rest.get(at..)).unwrap_or_default();
            }
            open.push(name);
            most = most.max(open.len());
            if most > TAGS {
                break;
            }
        }
    }
    most
}

/// Whether a tree is deeper than the view can draw. Walked by a list of its own, never by calling itself.
pub(crate) fn deep(root: &Node) -> bool {
    let mut stack = vec![(root, 0_usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > DEPTH || matches!(node, Node::Html(html) if tags(&html.value) > TAGS) {
            return true;
        }
        stack.extend(node.children().into_iter().flatten().map(|child| (child, depth + 1)));
    }
    false
}

/// Takes a tree apart without calling itself, as a deep one would be dropped.
pub(crate) fn dismantle(mut root: Node) {
    let mut stack: Vec<Node> = root.children_mut().map(std::mem::take).unwrap_or_default();
    while let Some(mut node) = stack.pop() {
        stack.extend(node.children_mut().map(std::mem::take).unwrap_or_default());
    }
}

/// The tree of `source` as the view reads it, with its math or as prose; `None` when the parser refuses it.
pub(crate) fn parse(source: &str, math: bool) -> Option<Node> {
    let mut options = ParseOptions::gfm();
    (options.constructs.math_text, options.constructs.math_flow) = (math, math);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| markdown::to_mdast(source, &options))).ok()?.ok()
}

/// The tree of a text the view can draw. What no one claims of the math is read again as prose, so that reading must
/// be shallow too.
pub(crate) fn tree(source: &str) -> Option<Node> {
    let root = parse(source, true)?;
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
    use super::tags;

    #[test]
    fn a_close_takes_only_what_a_reader_would_close() {
        assert_eq!(tags("<ul><li>a<li>b</ul><p>c<br><img src=x></p>"), 2);
        assert_eq!(tags("<svg><path/><path/></svg><!-- <div> --><!--><p><style><b><i></style></p>"), 2);
        let many = |unit: &str| tags(&format!("<div>{}", unit.repeat(40)));
        // What a reader ignores or keeps open is kept open here.
        for unit in ["<span><div></span>", "<div/>", "<div title=\"</div>\">", "<div><!--</div>-->", "<svg><td>"] {
            assert!(many(unit) > 32, "{unit}");
        }
    }
}
