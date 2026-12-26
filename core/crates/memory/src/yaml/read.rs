//! Untrusted YAML as a tree no deeper than an entry needs. Anchors, aliases, tags, a second
//! document and repeated keys are refused (docs/adr/0016), so nothing expands and nothing is
//! ambiguous.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::str::Chars;

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

/// The mapping of an entry, its sequences and the mappings in them.
const MAX_DEPTH: usize = 3;

/// A value.
pub(crate) enum Node {
    /// A scalar; `plain` when it was written without quotes or a block indicator.
    Scalar {
        text: String,
        plain: bool,
    },
    Sequence(Vec<Node>),
    Mapping(Vec<(String, Node)>),
}

/// The one document of `text`, or nothing when it is not YAML this reader takes. Errors are not
/// kept: they quote the text.
pub(crate) fn document(text: &str) -> Option<Node> {
    // YAML 1.1, which the Go host reads, breaks lines at these; YAML 1.2 does not. Refused raw,
    // so that no value is read two ways. The encoder writes them escaped.
    if text.contains(['\u{85}', '\u{2028}', '\u{2029}']) {
        return None;
    }
    // The parser is not ours: a panic in it is a refused file.
    catch_unwind(AssertUnwindSafe(|| parse(text))).ok().flatten()
}

fn next(parser: &mut Parser<Chars<'_>>) -> Option<Event> {
    parser.next_token().ok().map(|(event, _)| event)
}

fn parse(text: &str) -> Option<Node> {
    let mut parser = Parser::new(text.chars());
    matches!(next(&mut parser)?, Event::StreamStart).then_some(())?;
    matches!(next(&mut parser)?, Event::DocumentStart).then_some(())?;
    let first = next(&mut parser)?;
    let root = node(&mut parser, first, 1)?;
    matches!(next(&mut parser)?, Event::DocumentEnd).then_some(())?;
    matches!(next(&mut parser)?, Event::StreamEnd).then_some(())?;
    Some(root)
}

fn node(parser: &mut Parser<Chars<'_>>, event: Event, depth: usize) -> Option<Node> {
    match event {
        Event::Scalar(text, style, 0, None) => Some(Node::Scalar { text, plain: style == TScalarStyle::Plain }),
        Event::SequenceStart(0, None) if depth <= MAX_DEPTH => {
            let mut items = Vec::new();
            loop {
                match next(parser)? {
                    Event::SequenceEnd => return Some(Node::Sequence(items)),
                    event => items.push(node(parser, event, depth + 1)?),
                }
            }
        }
        Event::MappingStart(0, None) if depth <= MAX_DEPTH => {
            let mut fields: Vec<(String, Node)> = Vec::new();
            loop {
                match next(parser)? {
                    Event::MappingEnd => return Some(Node::Mapping(fields)),
                    Event::Scalar(key, _, 0, None) => {
                        // An entry has few fields, so a longer mapping is not one.
                        if fields.len() >= 32 || fields.iter().any(|(known, _)| *known == key) {
                            return None;
                        }
                        let first = next(parser)?;
                        let value = node(parser, first, depth + 1)?;
                        fields.push((key, value));
                    }
                    _ => return None,
                }
            }
        }
        _ => None,
    }
}
