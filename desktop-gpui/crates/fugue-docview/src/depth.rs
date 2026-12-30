//! How deep a document's own tree goes (FUG-496). The view converts and lays out what is nested by calling itself, so
//! a document nested deeper than anything a person writes is shown as its source. The depth is read from the tree of
//! the parser the view uses, and from the tags of each piece of HTML, which the view reads one at a time.
//!
//! Only for documents, on a thread of their own (`pieces`): messages have their own cap.

use markdown::mdast::Node;
use markdown::ParseOptions;

// The caps come from a release build on a thread of 512 KiB, the smallest the Kit reads on (macOS; 2 MiB on Linux).
// The first overflows there: 31 nested lists, 77 quotes, and in HTML 31 `ul`/`li` pairs, the lowest of the kinds
// measured (`span` 101, `div` 375). Each cap is about half of that.
/// Nodes inside one another: room for some fourteen lists or thirty quotes.
const DEPTH: usize = 30;
/// Tags that start in one piece of HTML.
const TAGS: usize = 32;
/// No HTML reader nests deeper than the tags that start in its text, comments and attributes counted with them.
fn tags(html: &str) -> usize {
    html.split('<').skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic())).count()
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
    fn every_tag_that_starts_counts_wherever_it_stands() {
        // Texts a reader nests although a close, a comment or a quote seems to say otherwise.
        for unit in ["<div =\">", "<!-- a --!><div>", "<select><iframe></select><div>", "<x_></x><div>", "<div/>"] {
            assert!(tags(&unit.repeat(40)) >= 40, "{unit}");
        }
        assert_eq!(tags("a < b, 1<2, </p> and <br>"), 1);
    }
}
