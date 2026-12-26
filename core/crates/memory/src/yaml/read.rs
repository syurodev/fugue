//! Untrusted YAML as a tree no deeper than an entry needs. Anchors, aliases, tags, a second
//! document and repeated keys are refused (docs/adr/0016), so nothing expands and nothing is
//! ambiguous.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::str::Chars;

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

use crate::checks::{ANCHORS_OVER, KEYWORDS_OVER, MAX_ANCHORS, MAX_KEYWORDS};

/// The mapping of an entry, its sequences and the mappings in them.
const MAX_DEPTH: usize = 3;

/// Why a text is not taken.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Refused {
    /// It holds a raw U+0085, U+2028 or U+2029.
    LineSeparator,
    /// A block below the top level states its indentation. The Go encoder, and so this one,
    /// writes a text of a list that starts with a space or a line feed with less indentation than
    /// it states, so what is read is not what was written.
    Indented,
    /// A list of an entry is longer than an entry may have; the sentence says which.
    TooMany(&'static str),
    /// Anything else.
    Broken,
}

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

/// The one document of `text`, or why this reader does not take it. The parser's errors are not
/// kept: they quote the text.
pub(crate) fn document(text: &str) -> Result<Node, Refused> {
    // YAML 1.1, which the Go host reads, breaks lines at these; YAML 1.2 does not. Refused raw,
    // so that no value is read two ways. The encoder writes them escaped.
    if text.contains(['\u{85}', '\u{2028}', '\u{2029}']) {
        return Err(Refused::LineSeparator);
    }
    // The parser also breaks a line at a carriage return alone, which no export holds raw.
    if text.match_indices('\r').any(|(at, _)| !text[at + 1..].starts_with('\n')) {
        return Err(Refused::Broken);
    }
    // The parser is not ours: a panic in it is a refused file.
    catch_unwind(AssertUnwindSafe(|| parse(text))).unwrap_or(Err(Refused::Broken))
}

/// The parser and the text it reads.
struct Source<'a> {
    parser: Parser<Chars<'a>>,
    lines: Vec<&'a str>,
}

impl Source<'_> {
    fn next(&mut self) -> Result<Event, Refused> {
        let (event, mark) = self.parser.next_token().map_err(|_| Refused::Broken)?;
        if let Event::Scalar(_, TScalarStyle::Literal | TScalarStyle::Folded, ..) = event {
            // The parser marks the content of a block, not its header, which is the last line
            // with text before that.
            let before = self.lines.get(..mark.line().saturating_sub(1)).ok_or(Refused::Broken)?;
            let line = before.iter().rev().find(|line| !line.trim().is_empty()).ok_or(Refused::Broken)?;
            let header = line.split_whitespace().next_back().filter(|word| word.starts_with(['|', '>'])).ok_or(Refused::Broken)?;
            // A field of the entry itself starts its line; its blocks are read as written.
            if line.starts_with([' ', '-']) && header.contains(|c: char| c.is_ascii_digit()) {
                return Err(Refused::Indented);
            }
        }
        Ok(event)
    }

    fn take(&mut self, wanted: Event) -> Result<(), Refused> {
        (self.next()? == wanted).then_some(()).ok_or(Refused::Broken)
    }
}

fn parse(text: &str) -> Result<Node, Refused> {
    let mut source = Source { parser: Parser::new(text.chars()), lines: text.split('\n').collect() };
    source.take(Event::StreamStart)?;
    source.take(Event::DocumentStart)?;
    let first = source.next()?;
    let root = node(&mut source, first, 1, LIST)?;
    source.take(Event::DocumentEnd)?;
    source.take(Event::StreamEnd)?;
    Ok(root)
}

/// The most items of a list, and what is said about one more.
type List = (usize, Refused);

/// A list that is not one of the two an entry has.
const LIST: List = (MAX_ANCHORS, Refused::Broken);

/// The most items of the value of `key`.
fn list_of(key: &str) -> List {
    match key {
        "keywords" => (MAX_KEYWORDS, Refused::TooMany(KEYWORDS_OVER)),
        "anchors" => (MAX_ANCHORS, Refused::TooMany(ANCHORS_OVER)),
        _ => LIST,
    }
}

/// The value that starts with `event`. A sequence stops at its first item too many, so a long
/// list costs no more than a full one.
fn node(source: &mut Source<'_>, event: Event, depth: usize, list: List) -> Result<Node, Refused> {
    match event {
        Event::Scalar(text, style, 0, None) => Ok(Node::Scalar { text, plain: style == TScalarStyle::Plain }),
        Event::SequenceStart(0, None) if depth <= MAX_DEPTH => {
            let (most, over) = list;
            let mut items = Vec::new();
            loop {
                match source.next()? {
                    Event::SequenceEnd => return Ok(Node::Sequence(items)),
                    _ if items.len() == most => return Err(over),
                    event => items.push(node(source, event, depth + 1, LIST)?),
                }
            }
        }
        Event::MappingStart(0, None) if depth <= MAX_DEPTH => {
            let mut fields: Vec<(String, Node)> = Vec::new();
            loop {
                match source.next()? {
                    Event::MappingEnd => return Ok(Node::Mapping(fields)),
                    Event::Scalar(key, _, 0, None) => {
                        // An entry has few fields, so a longer mapping is not one.
                        if fields.len() >= 32 || fields.iter().any(|(known, _)| *known == key) {
                            return Err(Refused::Broken);
                        }
                        let first = source.next()?;
                        let value = node(source, first, depth + 1, list_of(&key))?;
                        fields.push((key, value));
                    }
                    _ => return Err(Refused::Broken),
                }
            }
        }
        _ => Err(Refused::Broken),
    }
}
