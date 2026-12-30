//! The parts a text is drawn in (FUG-496): prose, fenced blocks, alerts and images. A piece of a document gets its
//! parts where the document is read (`drawn`), each with the definitions it refers to and each asked whether the view
//! can draw it, so that drawing only uses the result.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::SharedString;
use markdown::mdast::Node;

use crate::alerts::{self, Block};
use crate::depth;
use crate::fences::{content, split, Part};
use crate::images::{self, ImageOrProse};

/// One part of a text, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum View {
    Prose(SharedString),
    /// A fenced block as written, with its language and its code for the header's caption and copy button.
    Code {
        source: SharedString,
        language: Option<SharedString>,
        code: SharedString,
    },
    Alert {
        kind: alerts::Kind,
        title: SharedString,
        body: SharedString,
    },
    Image {
        alt: SharedString,
        src: SharedString,
    },
}

impl View {
    /// What of the part a view reads.
    #[cfg(test)]
    pub(crate) fn text(&self) -> Option<&SharedString> {
        match self {
            View::Prose(text) | View::Code { source: text, .. } | View::Alert { body: text, .. } => Some(text),
            View::Image { .. } => None,
        }
    }

    fn text_mut(&mut self) -> Option<&mut SharedString> {
        match self {
            View::Prose(text) | View::Code { source: text, .. } | View::Alert { body: text, .. } => Some(text),
            View::Image { .. } => None,
        }
    }
}

fn code(source: &str) -> View {
    let (language, code) = content(source);
    View::Code { source: source.to_owned().into(), language: language.map(|l| l.to_owned().into()), code: code.into() }
}

fn views(source: &str) -> Vec<View> {
    let owned = |text: &str| SharedString::from(text.to_owned());
    let mut out = Vec::new();
    for part in split(source) {
        match part {
            Part::Code(text) => out.push(code(text)),
            Part::Prose(text) => out.extend(alerts::split(text).into_iter().flat_map(|block| {
                match block {
                    Block::Prose(text) => images::split_images(&text)
                        .into_iter()
                        .map(|piece| match piece {
                            ImageOrProse::Prose(p) => View::Prose(owned(p)),
                            ImageOrProse::Image { alt, src } => View::Image { alt: owned(alt), src: owned(src) },
                        })
                        .collect::<Vec<_>>(),
                    Block::Math(text) => vec![code(&text)],
                    Block::Alert { kind, title, body } => vec![View::Alert { kind, title: owned(&title), body: owned(&body) }],
                }
            })),
        }
    }
    out
}

/// The parts of a text as they are drawn; `None` when it is drawn whole, as plain prose is.
pub(crate) fn of(source: &str) -> Option<Vec<View>> {
    let parts = views(source);
    (!matches!(parts.as_slice(), [View::Prose(_)])).then_some(parts)
}

/// What was found of the texts of a message that plain counts did not pass, so that each is read once.
#[derive(Default)]
pub(crate) struct Judged(Vec<(SharedString, bool)>);

impl Judged {
    fn passes(&mut self, text: &SharedString, before: &[(SharedString, bool)]) -> bool {
        // A refused text that has grown is not asked about again: a long hostile one would be read at every token.
        let known = before.iter().find(|(held, passed)| held == text || !passed && text.starts_with(held.as_str()));
        let passed = match known {
            Some(&(_, passed)) => passed,
            None => match depth::counted(text) {
                Some(true) => return true,
                Some(false) => false,
                None => depth::drawable(text),
            },
        };
        self.0.push((text.clone(), passed));
        passed
    }
}

/// The parts of the text of a message as they are drawn, one the view cannot draw as it is written; `None` when the
/// text is drawn whole.
pub(crate) fn of_message(source: &SharedString, judged: &mut Judged) -> Option<Vec<View>> {
    let mut parts = views(source);
    let before = std::mem::take(&mut judged.0);
    let mut refused = false;
    for part in &mut parts {
        // A fenced block read alone is code to its end, unless a bare carriage return ends a line in it.
        if matches!(part, View::Code { source, .. } if source.replace("\r\n", "").find('\r').is_none()) {
            continue;
        }
        let Some(text) = part.text_mut() else { continue };
        if !judged.passes(text, &before) {
            *text = depth::written(text).into();
            refused = true;
        }
    }
    (refused || !matches!(parts.as_slice(), [View::Prose(_)])).then_some(parts)
}

/// The definitions and footnotes `text` holds itself, by the view's own parser: one quoted in a code span is none.
fn held(text: &str) -> HashSet<String> {
    let mut held = HashSet::new();
    let Some(root) = Some(text).filter(|text| text.contains("]:")).and_then(|text| depth::parse(text, true)) else { return held };
    let mut stack = vec![&root];
    while let Some(node) = stack.pop() {
        match node {
            Node::Definition(n) => held.insert(n.identifier.clone()),
            Node::FootnoteDefinition(n) => held.insert(format!("^{}", n.identifier)),
            _ => false,
        };
        stack.extend(node.children().into_iter().flatten());
    }
    depth::dismantle(root);
    held
}

/// The footnotes `text` marks, as their definitions are named: the parser folds case both ways, so `ß` is `ss`.
fn marked(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split("[^")
        .skip(1)
        .filter_map(|after| after.split_once(']'))
        .map(|(name, _)| format!("^{}", name.to_lowercase().to_uppercase().to_lowercase()))
}

/// The definitions of a piece by their name, ready to be given to its parts.
pub(crate) struct Given<'a> {
    listed: &'a [(String, SharedString)],
    named: HashMap<&'a str, usize>,
}

impl<'a> Given<'a> {
    pub(crate) fn new(listed: &'a [(String, SharedString)]) -> Self {
        Self { listed, named: listed.iter().enumerate().map(|(at, (name, _))| (name.as_str(), at)).collect() }
    }

    /// `text` with what it refers to behind it: every link's definition, since its name may be wrapped over two lines
    /// here and draws nothing, and the footnotes it marks and those they mark in turn, each once. `room` is what may
    /// still be added over the whole document; `None` when it runs out.
    fn to(&self, text: &SharedString, room: &mut usize) -> Option<SharedString> {
        if self.listed.is_empty() {
            return Some(text.clone());
        }
        let mut seen = held(text);
        let links = self.listed.iter().filter(|(name, _)| !name.starts_with('^')).map(|(name, _)| name.clone());
        let mut wanted: Vec<String> = links.chain(marked(text)).collect();
        let mut taken = Vec::new();
        while let Some(name) = wanted.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let Some(&at) = self.named.get(name.as_str()) else { continue };
            let Some((_, definition)) = self.listed.get(at) else { continue };
            *room = room.checked_sub(definition.len())?;
            wanted.extend(marked(definition));
            taken.push(at);
        }
        if taken.is_empty() {
            return Some(text.clone());
        }
        taken.sort_unstable();
        let mut with = text.to_string();
        for (_, definition) in taken.iter().filter_map(|&at| self.listed.get(at)) {
            with.push_str("\n\n");
            with.push_str(definition);
        }
        Some(with.into())
    }
}

/// The parts of a piece of a document, ready: each with what it needs of the piece's definitions, and one the view
/// cannot draw as it is written. This is the gate: a text of a document reaches a view from here only. `None` when
/// the definitions to add are more than `room`.
pub(crate) fn drawn(text: &SharedString, given: &Given, room: &mut usize) -> Option<Arc<[View]>> {
    let mut parts = of(text).unwrap_or_else(|| vec![View::Prose(text.clone())]);
    for part in &mut parts {
        if let View::Prose(text) | View::Alert { body: text, .. } = part {
            *text = given.to(text, room)?;
        }
        if let Some(text) = part.text_mut() {
            if !depth::drawable(text) {
                *text = depth::written(text).into();
            }
        }
    }
    Some(parts.into())
}
