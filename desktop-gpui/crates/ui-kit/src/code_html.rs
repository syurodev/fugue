//! The `<style>` and `<script>` of a page, coloured as the language they hold (FUG-719). The Kit's HTML grammar would
//! hand them over by an injection query, which is off (`grammars.rs`): it takes every script for JavaScript and the
//! Kit's colouring cannot be stopped. Here each part is parsed in place and coloured by the query that can be, under
//! the one deadline of the page.

use std::ops::{ControlFlow, Range};
use std::time::Instant;

use gpui::HighlightStyle;
use gpui_component::highlighter::{HighlightTheme, LanguageRegistry};
use tree_sitter::{Node, ParseOptions, ParseState, Parser, Tree};

use crate::code_bounds::block_limit;
use crate::code_colors::shaped;
use crate::code_spans::{coloured, Spans};

/// The parts of one page that are read; later ones stay plain, so a page of many small ones starts no more parses.
pub(crate) const MAX_PARTS: usize = 64;

/// The text of one element, and the grammar it is read as.
pub(crate) struct Part {
    place: tree_sitter::Range,
    grammar: &'static str,
}

/// The parts of the page `tree`, read from `text`, in order.
pub(crate) fn parts(tree: &Tree, text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        let element = matches!(node.kind(), "style_element" | "script_element");
        if element {
            parts.extend(part(node, text));
            if parts.len() == MAX_PARTS {
                return parts;
            }
        }
        if !element && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return parts;
            }
        }
    }
}

/// The part of `element`: none unless it is closed, has a text and is of a type whose language is known.
fn part(element: Node<'_>, text: &str) -> Option<Part> {
    let mut cursor = element.walk();
    let (mut tag, mut held, mut closed) = (None, None, false);
    for child in element.children(&mut cursor) {
        match child.kind() {
            "start_tag" => tag = Some(child),
            "raw_text" => held = Some(child.range()).filter(|range| range.start_byte < range.end_byte),
            // `</style` with no `>` closes nothing yet.
            "end_tag" => closed = !child.has_error(),
            _ => {}
        }
    }
    let (tag, place) = (tag?, held.filter(|_| closed)?);
    // XML written in a page (SVG): the mark is no part of the language, and the query colours wrongly around it.
    if text.get(place.start_byte..place.end_byte)?.trim_start().starts_with("<![CDATA[") {
        return None;
    }
    let kind = value(tag, "type", text).unwrap_or_default();
    let lang = value(tag, "lang", text).unwrap_or_default();
    let grammar = if element.kind() == "style_element" {
        (matches!(kind.as_str(), "" | "text/css") && matches!(lang.as_str(), "" | "css")).then_some("css")
    } else {
        match (kind.as_str(), lang.as_str()) {
            ("application/json" | "importmap" | "speculationrules", _) => Some("json"),
            (other, _) if other.ends_with("+json") => Some("json"),
            ("" | "module" | "text/javascript" | "application/javascript", "" | "js") => Some("javascript"),
            ("" | "module" | "text/javascript" | "application/javascript", "ts" | "typescript") => Some("typescript"),
            _ => None,
        }
    }?;
    Some(Part { place, grammar })
}

/// The value of the attribute `name` of `tag`, in lower case.
fn value(tag: Node<'_>, name: &str, text: &str) -> Option<String> {
    let mut cursor = tag.walk();
    for attribute in tag.children(&mut cursor).filter(|child| child.kind() == "attribute") {
        let mut inner = attribute.walk();
        let mut pieces = attribute.children(&mut inner);
        let Some(found) = pieces.next() else { continue };
        if !text.get(found.byte_range())?.eq_ignore_ascii_case(name) {
            continue;
        }
        let value = pieces.find(|piece| matches!(piece.kind(), "attribute_value" | "quoted_attribute_value"));
        let range = value.map_or(0..0, |value| value.byte_range());
        return Some(text.get(range)?.trim_matches(['"', '\'']).trim().to_ascii_lowercase());
    }
    None
}

/// The tree of one part, with its nodes at their places in the page; none past `deadline`.
fn read(parser: &mut Parser, part: &Part, text: &str, deadline: Instant) -> Option<Tree> {
    let language = LanguageRegistry::singleton().language(part.grammar)?.language?;
    parser.set_language(&language).ok()?;
    parser.set_included_ranges(&[part.place]).ok()?;
    let mut progress = |_: &ParseState| {
        if Instant::now() >= deadline {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut progress);
    parser.parse_with_options(&mut |at, _| text.as_bytes().get(at..).unwrap_or_default(), None, Some(options))
}

/// Adds to `spans` the colours of `parts` until `deadline`: what is not done by then stays plain, as does a part whose
/// tree has a node wider than `widest` or is too deep.
pub(crate) fn colour_parts(spans: &mut Spans, parts: &[Part], text: &str, widest: usize, deadline: Instant) {
    let mut parser = Parser::new();
    for part in parts {
        let Some(tree) = read(&mut parser, part, text, deadline) else { break };
        if !shaped(&tree, widest) {
            continue;
        }
        let Ok(inner) = coloured(part.grammar, &tree, text, deadline) else { break };
        spans.add(inner);
    }
}

/// The styles of a code block of the chat that is a page with parts; none for any other, which the Kit colours.
pub(crate) fn block_styles(
    name: &str,
    tree: &Tree,
    code: &str,
    theme: &HighlightTheme,
    widest: usize,
    deadline: Instant,
) -> Option<Vec<(Range<usize>, HighlightStyle)>> {
    let mut parts = if name == "html" { parts(tree, code) } else { Vec::new() };
    // Parsed on the UI thread, where the C code of the TypeScript grammar may not stop (`block_limit`): all the
    // TypeScript of one page has the bound of one TypeScript block.
    let mut typed = block_limit("typescript");
    parts.retain(|part| {
        let left = typed.checked_sub(part.place.end_byte - part.place.start_byte);
        part.grammar != "typescript" || left.map(|left| typed = left).is_some()
    });
    if parts.is_empty() {
        return None;
    }
    let mut spans = coloured(name, tree, code, deadline).ok()?;
    colour_parts(&mut spans, &parts, code, widest, deadline);
    Some(spans.styles(0..code.len(), theme))
}

#[cfg(test)]
#[path = "code_html_tests.rs"]
mod tests;
