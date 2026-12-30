//! The places a link's `#name` can lead to in a document (FUG-496): its headings, named as GitHub names them, and its
//! `<a id>` and `<a name>` tags. Read off the parser's tree.

use std::collections::HashMap;

use markdown::mdast::Node;

/// Each name below `root` with its line, 0-based, in the order of the document. A heading named as one before it gets
/// `-1`, `-2` and so on.
pub(crate) fn of(root: &Node) -> Vec<(String, u32)> {
    let (mut found, mut seen) = (Vec::new(), HashMap::<String, u32>::new());
    // With each node the line of the one it is in: what was read again from a span of math counts its lines from it.
    let mut stack = vec![(root, 0)];
    while let Some((node, above)) = stack.pop() {
        let line = node.position().map_or(0, |at| at.start.line.saturating_sub(1) as u32).max(above);
        match node {
            Node::Heading(_) => {
                let name = slug(&words(node));
                let times = seen.entry(name.clone()).or_insert(0);
                found.push((if *times == 0 { name } else { format!("{name}-{times}") }, line));
                *times += 1;
            }
            Node::Html(html) => found.extend(tags(&html.value).map(|name| (name.to_lowercase(), line))),
            _ => {}
        }
        stack.extend(node.children().into_iter().flatten().rev().map(|child| (child, line)));
    }
    found
}

fn words(heading: &Node) -> String {
    let (mut text, mut stack) = (String::new(), vec![heading]);
    while let Some(node) = stack.pop() {
        match node {
            Node::Text(part) => text.push_str(&part.value),
            Node::InlineCode(part) => text.push_str(&part.value),
            Node::InlineMath(part) => text.push_str(&part.value),
            _ => stack.extend(node.children().into_iter().flatten().rev()),
        }
    }
    text
}

fn slug(text: &str) -> String {
    // Marks that stand on the letter before them stay: a name may be written decomposed.
    let kept = |c: &char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '\u{300}'..='\u{36f}');
    text.trim().to_lowercase().chars().filter(kept).map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// The values of `id` and `name` of the `a` tags of a piece of HTML.
fn tags(html: &str) -> impl Iterator<Item = &str> {
    let opened = html.split("<a ").skip(1).filter_map(|rest| rest.split('>').next());
    opened.flat_map(|tag| {
        let value = |key| tag.split_once(key).and_then(|(_, rest)| rest.split_once('"')).map(|(value, _)| value);
        [value("id=\""), value("name=\"")].into_iter().flatten()
    })
}

/// The name a link's destination asks for behind its `#`, decoded and in small letters.
pub fn fragment(destination: &str) -> Option<String> {
    let written = destination.split_once('#')?.1.as_bytes();
    let (mut bytes, mut at) = (Vec::with_capacity(written.len()), 0);
    while let Some(&byte) = written.get(at) {
        let hex = written.get(at + 1..at + 3).filter(|hex| byte == b'%' && hex.iter().all(u8::is_ascii_hexdigit));
        let decoded = hex.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        bytes.push(decoded.unwrap_or(byte));
        at += if decoded.is_some() { 3 } else { 1 };
    }
    let name = String::from_utf8(bytes).ok()?.to_lowercase();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_and_named_tags_are_places_a_link_finds() {
        let source = "# The `fugue` Guide: Part 1!\n\n> ## Cài đặt\n\n## Setup\n\n<a id=\"Old-Name\"></a>\n\n## Setup\n";
        let root = crate::depth::parse(source, true).unwrap_or_else(|| unreachable!());
        let found: Vec<(String, u32)> = of(&root);
        let want = [("the-fugue-guide-part-1", 0), ("cài-đặt", 2), ("setup", 4), ("old-name", 6), ("setup-1", 8)];
        assert_eq!(found, want.map(|(name, line)| (name.to_owned(), line)));
    }

    #[test]
    fn a_tag_in_a_span_read_again_stands_at_its_own_paragraph() {
        let root = crate::depth::tree("# A\n\nb $<a id=\"x\"></a>$").unwrap_or_else(|| unreachable!());
        assert_eq!(of(&root), [("a".to_owned(), 0), ("x".to_owned(), 2)]);
    }

    #[test]
    fn a_destination_names_a_place_behind_its_hash() {
        assert_eq!(fragment("#Setup").as_deref(), Some("setup"));
        assert_eq!(fragment("other.md#c%C3%A0i-%zz").as_deref(), Some("cài-%zz"));
        assert!(fragment("other.md").is_none() && fragment("#").is_none() && fragment("#%FF").is_none());
    }
}
