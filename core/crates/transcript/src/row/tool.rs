//! What a tool call is about, read from its name and the vendor's JSON input. Every value is the
//! vendor's text: displayed, never acted on.

use std::sync::LazyLock;

use regex::Regex;

use super::item::one_line;
use super::labels::*;
use crate::json::{Type, Value};
use crate::text::{lower, opaque_debug};

/// The few fields a row shows from a tool's input.
#[derive(Default)]
pub(crate) struct ToolInput {
    pub file_path: String,
    pub command: String,
    pub pattern: String,
    pub directory: String,
    pub url: String,
    pub description: String,
    pub start_line: i64,
    pub end_line: i64,
}

opaque_debug!(ToolInput);

fn string_field(object: Value<'_>, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| object.get(key).and_then(Value::string).filter(|value| !value.trim().is_empty()))
        .map(|value| value.into_owned())
        .unwrap_or_default()
}

/// A positive number, cut to an integer as the Go host on amd64 does.
fn int_field(object: Value<'_>, key: &str) -> i64 {
    let number = object.get(key).filter(|v| v.kind() == Type::Number).and_then(|v| v.raw().parse::<f64>().ok());
    match number {
        Some(value) if value.is_finite() && value > 0.0 => {
            // Out of range converts to the smallest integer there.
            if value >= 9_223_372_036_854_775_807.0 {
                i64::MIN
            } else {
                value as i64
            }
        }
        _ => 0,
    }
}

/// The file a tool call was asked to work on, under any of the names vendors give it; empty when it names none.
pub fn tool_file(input: &str) -> String {
    parse_tool_input(input).file_path
}

pub(crate) fn parse_tool_input(input: &str) -> ToolInput {
    if input.trim().is_empty() {
        return ToolInput::default();
    }
    let Some(object) = Value::decoded(input).filter(|v| v.kind() == Type::Object) else {
        return ToolInput::default();
    };
    let (offset, limit) = (int_field(object, "offset"), int_field(object, "limit"));
    let mut start_line = int_field(object, "start_line");
    if start_line == 0 {
        start_line = offset;
    }
    let mut end_line = int_field(object, "end_line");
    if end_line == 0 && start_line > 0 && limit > 0 {
        end_line = start_line.wrapping_add(limit).wrapping_sub(1);
    }
    ToolInput {
        file_path: string_field(object, &["file_path", "path", "filePath", "target_file"]),
        command: string_field(object, &["command", "cmd"]),
        pattern: string_field(object, &["pattern", "query", "regex", "q"]),
        directory: string_field(object, &["directory", "dir", "search_path"]),
        url: string_field(object, &["url"]),
        description: string_field(object, &["description"]),
        start_line,
        end_line,
    }
}

static UPPER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{Lu}").ok());
static LOWER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{Ll}").ok());
static DIGIT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{Nd}").ok());
static LETTER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{L}").ok());

fn in_class(c: char, class: &LazyLock<Option<Regex>>) -> bool {
    class.as_ref().is_some_and(|class| class.is_match(c.encode_utf8(&mut [0; 4])))
}

/// Go's `unicode.IsUpper`, `IsLower` and `IsDigit`: the general categories Lu, Ll and Nd.
fn is_upper(c: char) -> bool {
    c.is_ascii_uppercase() || !c.is_ascii() && in_class(c, &UPPER)
}

fn is_lower(c: char) -> bool {
    c.is_ascii_lowercase() || !c.is_ascii() && in_class(c, &LOWER)
}

pub(crate) fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || !c.is_ascii() && in_class(c, &DIGIT)
}

pub(crate) fn is_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || !c.is_ascii() && in_class(c, &LETTER)
}

/// The lower-case words of a tool name, split on `_`, `-`, `.`, whitespace and camelCase.
fn tool_words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        let before = previous.replace(c);
        let separator = matches!(c, '_' | '-' | '.') || c.is_whitespace();
        // A word starts after a lower-case letter or digit (`readFile`), or before the last capital
        // of an acronym run (`HTTPServer`).
        let camel =
            is_upper(c) && before.is_some_and(|b| is_lower(b) || is_digit(b) || is_upper(b) && chars.peek().is_some_and(|&n| is_lower(n)));
        if (separator || camel) && !current.is_empty() {
            words.push(lower(&current));
            current.clear();
        }
        if !separator {
            current.push(c);
        }
    }
    if !current.is_empty() {
        words.push(lower(&current));
    }
    words
}

/// Each verb and the word sequences that name it, in the order they are tried.
const VERBS: [(&str, &[&[&str]]); 11] = [
    (VERB_PLAN, &[&["plan"], &["todo"]]),
    (VERB_SUBAGENT, &[&["subagent"], &["agent"], &["task"]]),
    (VERB_READ, &[&["read"], &["view"], &["cat"]]),
    (VERB_CREATED, &[&["write"], &["create", "file"]]),
    (VERB_DELETED, &[&["delete"], &["remove", "file"]]),
    (VERB_EDITED, &[&["edit"], &["patch"], &["replace"]]),
    (VERB_LISTED, &[&["list", "dir"], &["find", "by", "name"], &["glob"], &["ls"]]),
    (VERB_WEB, &[&["web", "search"], &["search", "web"]]),
    (VERB_SEARCHED, &[&["grep"], &["search"]]),
    (VERB_RAN, &[&["bash"], &["shell"], &["command"], &["exec"], &["terminal"]]),
    (VERB_FETCHED, &[&["fetch"], &["http"], &["web"]]),
];

/// The verb of a tool name. Tokens are word sequences, so `ls` does not match `tools`. An `mcp__`
/// tool and an unknown one are "called".
pub(crate) fn classify_tool(name: &str) -> &'static str {
    if name.as_bytes().get(..5).is_some_and(|p| p.eq_ignore_ascii_case(b"mcp__")) {
        return VERB_CALLED;
    }
    let words = tool_words(name);
    let has = |token: &&[&str]| words.windows(token.len()).any(|window| window.iter().zip(token.iter()).all(|(a, b)| a == b));
    VERBS.iter().find(|(_, tokens)| tokens.iter().any(has)).map_or(VERB_CALLED, |(verb, _)| verb)
}

/// Joins the lines a `continuation` ends, dropping the space that leads the next one.
fn join_continued(text: &str, continuation: &str) -> String {
    let mut parts = text.split(continuation);
    let mut out = parts.next().unwrap_or("").to_string();
    // A part that is all space leaves the next continuation to join what follows it.
    for part in parts {
        out.push(' ');
        out.push_str(part.trim_start());
    }
    out
}

/// A command as a row title: lines joined by a `\` continuation read as one, and only the first of
/// the remaining lines is kept, with its whitespace collapsed.
pub fn command_title(command: &str) -> String {
    let joined = join_continued(&join_continued(command, "\\\r\n"), "\\\n");
    one_line(joined.split('\n').next().unwrap_or(""))
}
