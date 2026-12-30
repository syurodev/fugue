//! A document cut into pieces for the reading view (FUG-496), so that a line or a heading has a place to scroll to.
//! It is cut only between the top-level blocks the Markdown parser of the view itself reports, so that a table, a fence,
//! a list or a comment is never cut in two. A piece is read on its own, so it is given the definitions and footnotes it
//! refers to. A document too deep to draw has no pieces: it is shown as its source, and nothing of
//! it reaches the view. Call it off the UI thread.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::SharedString;
use markdown::mdast::Node;

use crate::anchors;
use crate::answer::{self, Answered};
use crate::depth;
use crate::parts::{self, Given, View};

/// A new piece starts at the next block once one has this many bytes, and at every heading.
const PIECE: usize = 1024;
/// Room for the parser, and for the drop of any tree it can make.
pub(crate) const STACK: usize = 64 * 1024 * 1024;
/// The most that definitions may add to the parts of one document, over all of them: each is copied into every part
/// that refers to it, and each part is parsed.
const EXPANSION: usize = 1024 * 1024;

/// Why a document has no pieces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Nested deeper than the view draws, or a text the parser does not take.
    Nested,
    /// Its definitions and footnotes, repeated where they are referred to, come to too much.
    Expands,
    /// Whoever asked gave up, or the thread that reads ended with no answer.
    Slow,
}

/// One piece of a document and the lines it covers, 0-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: SharedString,
    /// The names a link finds in these lines, each with its line.
    pub anchors: Arc<[(String, u32)]>,
    /// What the view is handed for the text.
    pub(crate) drawn: Arc<[View]>,
    pub line: u32,
    pub lines: u32,
}

/// The piece that holds `line`, 0-based.
pub fn piece_of(pieces: &[Piece], line: u32) -> usize {
    pieces.partition_point(|piece| piece.line <= line).saturating_sub(1)
}

/// What one top-level block says about definitions.
#[derive(Default)]
struct Links {
    /// Name, bytes, and the names the definition itself refers to.
    defines: Vec<(String, usize, usize, Vec<String>)>,
    uses: Vec<String>,
}

fn used(node: &Node) -> Option<String> {
    match node {
        Node::LinkReference(n) => Some(n.identifier.clone()),
        Node::ImageReference(n) => Some(n.identifier.clone()),
        Node::FootnoteReference(n) => Some(format!("^{}", n.identifier)),
        _ => None,
    }
}

/// Walks a node and all below it by a list of its own, never by calling itself.
fn walk<'a>(node: &'a Node, mut each: impl FnMut(&'a Node)) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        each(node);
        stack.extend(node.children().into_iter().flatten().rev());
    }
}

fn links(block: &Node) -> Links {
    let mut found = Links::default();
    walk(block, |node| {
        let at = node.position().map(|at| (at.start.offset, at.end.offset));
        let name = match node {
            Node::Definition(n) => Some(n.identifier.clone()),
            Node::FootnoteDefinition(n) => Some(format!("^{}", n.identifier)),
            _ => None,
        };
        if let (Some(name), Some((from, to))) = (name, at) {
            let mut uses = Vec::new();
            walk(node, |inner| uses.extend(used(inner)));
            found.defines.push((name, from, to, uses));
        }
        found.uses.extend(used(node));
    });
    found
}

/// What a read of a document answers.
pub type Read = Result<Vec<Piece>, Refusal>;

/// Reads the pieces of `source` on a thread of its own, or says why it is to be shown as its source. A thread cannot
/// be stopped from outside: it looks between its steps whether it was given up, and whoever asks keeps one at a time.
pub fn read_pieces(source: Arc<str>) -> Answered<Read> {
    let (answer, answered) = answer::answer();
    let reader = std::thread::Builder::new().name("document".into()).stack_size(STACK);
    // A thread that cannot start drops the sender, which reads as no pieces.
    drop(reader.spawn(move || {
        let read = cut(&source, &|| answer.given_up());
        answer.send(read);
    }));
    answered
}

fn cut(source: &str, given_up: &dyn Fn() -> bool) -> Read {
    let root = depth::tree(source).ok_or(Refusal::Nested)?;
    // The bytes and lines of each piece, and what its blocks define and use.
    let mut cut: Vec<(usize, usize, u32, u32, Links)> = Vec::new();
    // The bytes at which a piece of too crowded HTML starts: alone, so that only it is shown as written.
    let mut plain: HashSet<usize> = HashSet::new();
    // Each definition with its text, held once, and what it refers to in turn.
    let mut definitions: HashMap<String, (SharedString, Vec<String>)> = HashMap::new();
    for block in root.children().into_iter().flatten() {
        let Some(at) = block.position() else { continue };
        // From the start of its first line: the indent of an indented block is part of it.
        let from = depth::line_start(source, at.start.offset);
        let (to, first, last) = (at.end.offset, at.start.line.saturating_sub(1) as u32, at.end.line as u32);
        let found = links(block);
        for (name, start, end, uses) in &found.defines {
            let text = || SharedString::from(source.get(*start..*end).unwrap_or_default().to_owned());
            definitions.entry(name.clone()).or_insert_with(|| (text(), uses.clone()));
        }
        let crowded = depth::crowded_text(source.get(from..to).unwrap_or_default());
        if crowded {
            plain.insert(from);
        }
        // A definition draws nothing, so it never starts a piece.
        let starts = cut.last().is_none_or(|(begun, end, ..)| {
            crowded
                || plain.contains(begun)
                || matches!(block, Node::Heading(_))
                || end - begun >= PIECE && !matches!(block, Node::Definition(_))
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
    let named = anchors::of(&root);
    depth::dismantle(root);
    let mut room = EXPANSION;
    if cut.is_empty() {
        let lines = u32::try_from(source.lines().count()).unwrap_or(u32::MAX);
        let text = SharedString::from(source.to_owned());
        let drawn = parts::drawn(&text, &Given::new(&[]), &mut room).ok_or(Refusal::Expands)?;
        return Ok(vec![Piece { text, drawn, anchors: named.into(), line: 0, lines }]);
    }
    let pieces = cut.into_iter().map(|(from, to, line, end, found)| {
        if given_up() {
            return Err(Refusal::Slow);
        }
        let text = SharedString::from(source.get(from..to).unwrap_or_default().to_owned());
        // Also those the piece holds itself: a part of the piece may not.
        let mut wanted: Vec<&str> = found.uses.iter().map(String::as_str).collect();
        wanted.extend(found.defines.iter().map(|(name, ..)| name.as_str()));
        let (mut seen, mut listed, mut at) = (HashSet::new(), Vec::new(), 0);
        while let Some(name) = wanted.get(at).copied() {
            at += 1;
            let Some((definition, uses)) = definitions.get(name).filter(|_| seen.insert(name)) else { continue };
            wanted.extend(uses.iter().map(String::as_str));
            listed.push((name.to_owned(), definition.clone()));
        }
        // Names are in the order of their lines, so each piece finds its own without reading them all.
        let held = named.partition_point(|(_, at)| *at < line)..named.partition_point(|(_, at)| *at < end);
        let within = named.get(held).unwrap_or_default().iter().cloned().collect();
        let drawn = parts::drawn(&text, &Given::new(&listed), &mut room).ok_or(Refusal::Expands)?;
        Ok(Piece { text, drawn, anchors: within, line, lines: end.saturating_sub(line).max(1) })
    });
    pieces.collect()
}

#[cfg(test)]
#[path = "pieces_tests.rs"]
mod tests;
