//! What a card shows of the input: the command or file path of a JSON tool input and how many
//! other fields it has, with the whole input behind "Show full". The port of
//! `approval_card_preview.go` and `pickDisplayInput`.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::escape::{escape, escape_again, escape_start, Joining, MARKS_PER_CHARACTER};
use crate::json::{tokens, Token};
use crate::model::CardPreview;
use crate::unicode::{is_mark, is_rtl, needs_escape};
use crate::{FULL_INPUT_MAX_BYTES, PREVIEW_MAX_BYTES};

/// The field of a tool input a card shows.
#[derive(Default)]
pub(crate) struct DisplayInput {
    /// The input is a JSON object.
    pub(crate) object: bool,
    pub(crate) fields: usize,
    /// `command` or `file_path`, with its text.
    pub(crate) found: Option<(&'static str, String)>,
}

/// The command, or else the file path, of an input that is one JSON object. A field named twice
/// counts once and its last value is the one that counts, as for the vendor that runs it.
pub(crate) fn display_input(input: &str) -> DisplayInput {
    shown_input(input, &["command", "file_path"])
}

/// The tool whose card shows the plan it asks to carry out (ADR 0015).
const PLAN_TOOL: &str = "ExitPlanMode";

fn shown_input(input: &str, names: &[&'static str]) -> DisplayInput {
    let Some(tokens) = tokens(input) else { return DisplayInput::default() };
    if !matches!(tokens.first(), Some(Token::Open('{'))) {
        return DisplayInput::default();
    }
    let mut fields: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut depth = 0_usize;
    let mut key = None;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Open(_) => depth += 1,
            Token::Close(_) => {
                depth -= 1;
                if depth == 0 && at + 1 != tokens.len() {
                    return DisplayInput::default();
                }
            }
            Token::Key(name) if depth == 1 => key = Some(name.as_str()),
            _ => {}
        }
        // The value of the field named last.
        if depth >= 1 && !matches!(token, Token::Key(_)) {
            if let Some(name) = key.take() {
                let text = match token {
                    Token::Text(text) => Some(text.as_str()),
                    _ => None,
                };
                fields.insert(name, text);
            }
        }
    }
    let found = names.iter().copied().find_map(|name| {
        let text = fields.get(name).copied().flatten()?;
        (!text.trim().is_empty()).then(|| (name, text.to_string()))
    });
    DisplayInput { object: true, fields: fields.len(), found }
}

pub(crate) fn card_preview(tool: &str, detail: &str, body: &str) -> CardPreview {
    let input = if tool == PLAN_TOOL { shown_input(detail, &["plan"]) } else { display_input(detail) };
    let mut preview = CardPreview { language: "text", ..CardPreview::default() };
    if let Some((key, value)) = &input.found {
        // The whole input, the value with it, is read below for what the card flags.
        let text = escape_start(value, PREVIEW_MAX_BYTES);
        preview.hidden_field_count = input.fields - 1;
        if *key == "command" {
            preview.language = "sh";
        }
        if !json_full_input(&mut preview, detail) {
            full_input(&mut preview, detail, true);
        }
        preview.text = text.text;
        preview.text_truncated = text.truncated;
        preview.has_hidden_characters |= text.hidden;
        preview.has_rtl_characters |= text.rtl;
        return preview;
    }
    let from_detail = !detail.is_empty();
    let shown = if from_detail { detail } else { body };
    let text = escape(shown, PREVIEW_MAX_BYTES, true);
    if input.object {
        preview.language = "json";
    }
    if !(from_detail && json_full_input(&mut preview, shown)) && text.truncated {
        full_input(&mut preview, shown, from_detail);
    }
    preview.text = text.text;
    preview.text_truncated = text.truncated;
    preview.has_hidden_characters |= text.hidden;
    preview.has_rtl_characters |= text.rtl;
    preview
}

/// The whole input, escaped and capped. When it is the detail and comes out unchanged it is not
/// sent twice.
fn full_input(preview: &mut CardPreview, source: &str, is_detail: bool) {
    let out = escape(source, FULL_INPUT_MAX_BYTES, true);
    preview.has_hidden_characters = out.hidden;
    preview.has_rtl_characters = out.rtl;
    preview.full_input_truncated = out.truncated;
    if is_detail && out.text == source && !out.truncated {
        preview.full_input_is_detail = true;
    } else {
        preview.full_input = out.text;
    }
}

/// A control character written as a JSON escape is invisible in the source and not in the value:
/// when a string or key holds one, the input is written again with each one visible.
fn json_full_input(preview: &mut CardPreview, detail: &str) -> bool {
    let Some(rendered) = render(detail) else { return false };
    if !rendered.hidden && !rendered.rtl {
        return false;
    }
    let out = escape_again(&rendered.text, FULL_INPUT_MAX_BYTES, true);
    preview.has_hidden_characters |= rendered.hidden || out.hidden;
    preview.has_rtl_characters |= rendered.rtl;
    preview.full_input = out.text;
    preview.full_input_truncated = out.truncated;
    true
}

#[derive(Default)]
struct Rendered {
    text: String,
    hidden: bool,
    rtl: bool,
}

impl Rendered {
    /// A JSON string with every invisible and right-to-left character as an escape.
    fn string(&mut self, value: &str) {
        let mut joining = Joining::default();
        let mut chars = value.chars();
        let mut marks = 0_usize;
        self.text.push('"');
        while let Some(c) = chars.next() {
            if joining.allows(c, chars.clone().next()) {
                self.text.push(c);
                continue;
            }
            joining = Joining::default();
            marks = if is_mark(c) { marks + 1 } else { 0 };
            match c {
                '"' | '\\' => {
                    self.text.push('\\');
                    self.text.push(c);
                }
                '\n' => self.text.push_str("\\n"),
                '\t' => self.text.push_str("\\t"),
                c if needs_escape(c) || is_rtl(c) || marks > MARKS_PER_CHARACTER => {
                    if needs_escape(c) || marks > MARKS_PER_CHARACTER {
                        self.hidden = true;
                    } else {
                        self.rtl = true;
                    }
                    // Writing into a `String` cannot fail.
                    let _ = write!(self.text, "\\u{{{:X}}}", u32::from(c));
                }
                c => {
                    self.text.push(c);
                    joining.follow(c, true);
                }
            }
        }
        self.text.push('"');
    }
}

fn render(source: &str) -> Option<Rendered> {
    let mut out = Rendered::default();
    // For each open object or array, whether it has a member.
    let mut members: Vec<bool> = Vec::new();
    let mut after_key = false;
    for token in tokens(source)? {
        if let Token::Close(c) = token {
            out.text.push(c);
            members.pop();
            continue;
        }
        if !after_key {
            if let Some(has) = members.last_mut() {
                if std::mem::replace(has, true) {
                    out.text.push(',');
                }
            }
        }
        after_key = false;
        match token {
            Token::Open(c) => {
                out.text.push(c);
                members.push(false);
            }
            Token::Key(key) => {
                out.string(&key);
                out.text.push(':');
                after_key = true;
            }
            Token::Text(text) => out.string(&text),
            Token::Literal(literal) => out.text.push_str(literal),
            Token::Close(_) => {}
        }
    }
    Some(out)
}
