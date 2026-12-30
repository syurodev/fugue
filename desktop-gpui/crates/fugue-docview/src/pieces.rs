//! A document cut into pieces for the reading view (FUG-496), so that a line or a heading has a place to scroll to.
//! It is cut only between the top-level blocks the Markdown parser of the view itself reports, so that a table, a fence,
//! a list or a comment is never cut in two. A piece is read on its own, so it is given the definitions and footnotes it
//! refers to. Parsing a long document takes a while: call it off the UI thread.

use std::collections::{HashMap, HashSet};

use gpui::SharedString;
use markdown::mdast::Node;
use markdown::ParseOptions;

use crate::nesting;

/// A new piece starts at the next block once one has this many bytes, and at every heading.
const PIECE: usize = 1024;

/// One piece of a document and the lines it covers, 0-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: SharedString,
    pub line: u32,
    pub lines: u32,
}

/// The piece that holds `line`, 0-based.
pub fn piece_of(pieces: &[Piece], line: u32) -> usize {
    pieces.partition_point(|piece| piece.line <= line).saturating_sub(1)
}

fn options() -> ParseOptions {
    let mut options = ParseOptions::gfm();
    (options.constructs.math_text, options.constructs.math_flow) = (true, true);
    options.constructs.frontmatter = true;
    options
}

/// What one top-level block says about definitions.
#[derive(Default)]
struct Links {
    defines: Vec<(String, usize, usize)>,
    uses: Vec<String>,
}

/// Walks a block by a list of its own, never by calling itself.
fn links(block: &Node) -> Links {
    let mut found = Links::default();
    let mut stack = vec![block];
    while let Some(node) = stack.pop() {
        let at = node.position().map(|at| (at.start.offset, at.end.offset));
        match (node, at) {
            (Node::Definition(n), Some((from, to))) => found.defines.push((n.identifier.clone(), from, to)),
            (Node::FootnoteDefinition(n), Some((from, to))) => found.defines.push((format!("^{}", n.identifier), from, to)),
            (Node::LinkReference(n), _) => found.uses.push(n.identifier.clone()),
            (Node::ImageReference(n), _) => found.uses.push(n.identifier.clone()),
            (Node::FootnoteReference(n), _) => found.uses.push(format!("^{}", n.identifier)),
            _ => {}
        }
        stack.extend(node.children().into_iter().flatten().rev());
    }
    found
}

/// Takes a tree apart without calling itself, as a deep one would be dropped.
fn dismantle(mut root: Node) {
    let mut stack: Vec<Node> = root.children_mut().map(std::mem::take).unwrap_or_default();
    while let Some(mut node) = stack.pop() {
        stack.extend(node.children_mut().map(std::mem::take).unwrap_or_default());
    }
}

fn whole(source: &str, text: SharedString) -> Vec<Piece> {
    let lines = u32::try_from(source.lines().count()).unwrap_or(u32::MAX);
    vec![Piece { text, line: 0, lines }]
}

/// The pieces of `source`. A document nested too deep to draw, or one the parser refuses, is one piece.
pub fn pieces(source: &str) -> Vec<Piece> {
    if let std::borrow::Cow::Owned(plain) = nesting::tame(source) {
        return whole(source, plain.into());
    }
    let options = options();
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| markdown::to_mdast(source, &options)));
    let Ok(Ok(root)) = parsed else { return whole(source, source.to_owned().into()) };

    // The bytes and lines of each piece, and what its blocks define and use.
    let mut cut: Vec<(usize, usize, u32, u32, Links)> = Vec::new();
    let mut definitions: HashMap<String, (usize, usize)> = HashMap::new();
    for block in root.children().into_iter().flatten() {
        let Some(at) = block.position() else { continue };
        // From the start of its first line: the indent of an indented block is part of it.
        let from = source.get(..at.start.offset).and_then(|before| before.rfind('\n')).map_or(0, |n| n + 1);
        let (to, first, last) = (at.end.offset, at.start.line.saturating_sub(1) as u32, at.end.line as u32);
        let found = links(block);
        for (name, start, end) in &found.defines {
            definitions.entry(name.clone()).or_insert((*start, *end));
        }
        // A definition draws nothing, so it never starts a piece.
        let starts = cut.last().is_none_or(|(begun, end, ..)| {
            matches!(block, Node::Heading(_)) || end - begun >= PIECE && !matches!(block, Node::Definition(_))
        });
        match cut.last_mut() {
            Some((_, end, _, ends, held)) if !starts => {
                (*end, *ends) = (to, last);
                held.defines.extend(found.defines);
                held.uses.extend(found.uses);
            }
            _ => cut.push((from, to, first, last, found)),
        }
    }
    dismantle(root);
    if cut.is_empty() {
        return whole(source, source.to_owned().into());
    }
    cut.into_iter()
        .map(|(from, to, line, end, found)| {
            let mut text = source.get(from..to).unwrap_or_default().to_owned();
            let mut given: HashSet<&str> = found.defines.iter().map(|(name, ..)| name.as_str()).collect();
            for name in &found.uses {
                if let Some((start, stop)) = definitions.get(name).filter(|_| given.insert(name)) {
                    text.push_str("\n\n");
                    text.push_str(source.get(*start..*stop).unwrap_or_default());
                }
            }
            Piece { text: text.into(), line, lines: end.saturating_sub(line).max(1) }
        })
        .collect()
}

#[cfg(test)]
#[path = "pieces_tests.rs"]
mod tests;
