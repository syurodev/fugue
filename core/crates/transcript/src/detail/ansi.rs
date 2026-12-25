//! Terminal output: escape sequences become plain text plus styled spans, so a client colours without
//! parsing ANSI. Only the SGR subset that carries meaning is kept; every other sequence is consumed
//! and dropped. Any string goes in, plain text comes out.

use crate::text::opaque_debug;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// A longer output keeps its text and its first spans.
const MAX_SPANS: usize = 20_000;

/// Styles `text[start..end]` of a terminal body. `fg` is 0 for the default colour, else 1 to 8:
/// black, red, green, yellow, blue, magenta, cyan, white.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
#[allow(missing_docs)]
pub struct TerminalSpan {
    pub start: usize,
    pub end: usize,
    pub fg: u8,
    pub bold: bool,
    pub dim: bool,
}

/// Text with escape sequences removed and the spans that style it.
#[derive(Default, PartialEq)]
#[allow(missing_docs)]
pub struct Stripped {
    pub text: String,
    pub spans: Vec<TerminalSpan>,
}

opaque_debug!(Stripped);

#[derive(Clone, Copy, Default)]
struct Style {
    fg: u8,
    bold: bool,
    dim: bool,
}

impl Style {
    fn plain(self) -> bool {
        self.fg == 0 && !self.bold && !self.dim
    }
}

struct Writer {
    out: String,
    spans: Vec<TerminalSpan>,
    style: Style,
    start: usize,
}

impl Writer {
    /// Ends the span that began at `start`, when the style is not plain and text was written.
    fn close(&mut self) {
        let Style { fg, bold, dim } = self.style;
        if !self.style.plain() && self.out.len() > self.start && self.spans.len() < MAX_SPANS {
            self.spans.push(TerminalSpan { start: self.start, end: self.out.len(), fg, bold, dim });
        }
        self.start = self.out.len();
    }
}

/// Removes every escape sequence and carriage return.
pub fn strip_ansi(input: &str) -> Stripped {
    if !input.as_bytes().contains(&ESC) {
        return Stripped { text: input.replace('\r', ""), spans: Vec::new() };
    }
    let mut writer = Writer { out: String::with_capacity(input.len()), spans: Vec::new(), style: Style::default(), start: 0 };
    let mut rest = input;
    while let Some(at) = rest.find(['\n', '\r', '\u{1b}']) {
        writer.out.push_str(rest.get(..at).unwrap_or(""));
        let tail = rest.get(at..).unwrap_or("");
        match tail.as_bytes().first() {
            Some(b'\n') => {
                // A span never crosses a line, so a client styles line by line.
                writer.close();
                writer.out.push('\n');
                writer.start = writer.out.len();
                rest = tail.get(1..).unwrap_or("");
            }
            Some(b'\r') => rest = tail.get(1..).unwrap_or(""),
            _ => {
                let escape = skip_escape(tail);
                if let Some(params) = escape.sgr {
                    writer.close();
                    writer.style = apply_sgr(writer.style, params);
                }
                rest = tail.get(escape.length..).unwrap_or("");
            }
        }
    }
    writer.out.push_str(rest);
    writer.close();
    Stripped { text: writer.out, spans: writer.spans }
}

struct Escape<'a> {
    length: usize,
    /// The parameters of a sequence that selects a style.
    sgr: Option<&'a str>,
}

/// Reads the escape sequence `text` starts with.
fn skip_escape(text: &str) -> Escape<'_> {
    let length = match text.as_bytes().get(1) {
        None | Some(b'\n') => 1,
        Some(b'[') => return skip_csi(text),
        Some(b']') => skip_osc(text.as_bytes()),
        // A two-byte escape: the second is a whole character, so a multi-byte one is never split.
        Some(_) => 1 + text.get(1..).and_then(|rest| rest.chars().next()).map_or(0, char::len_utf8),
    };
    Escape { length, sgr: None }
}

/// `ESC [ parameters intermediates final`. A sequence cut short by a newline or the end is dropped.
fn skip_csi(text: &str) -> Escape<'_> {
    let bytes = text.as_bytes();
    let run = |from: usize, low: u8, high: u8| {
        from + bytes.get(from..).map_or(0, |rest| rest.iter().take_while(|&&b| (low..=high).contains(&b)).count())
    };
    let params_end = run(2, b'0', b'?');
    let end = run(params_end, b' ', b'/');
    match bytes.get(end) {
        Some(&last @ b'@'..=b'~') => Escape { length: end + 1, sgr: text.get(2..params_end).filter(|_| last == b'm') },
        _ => Escape { length: end, sgr: None },
    }
}

/// A window title or a hyperlink: it ends at BEL or `ESC \`; unterminated, it ends at the line.
fn skip_osc(bytes: &[u8]) -> usize {
    let mut at = 2;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            BEL => return at + 1,
            b'\n' => break,
            ESC if bytes.get(at + 1) == Some(&b'\\') => return at + 2,
            _ => at += 1,
        }
    }
    at
}

/// Applies one SGR parameter list. Unknown codes leave the style alone and extended colours are
/// skipped whole.
fn apply_sgr(mut style: Style, params: &str) -> Style {
    let mut codes = params.split(';');
    while let Some(raw) = codes.next() {
        // An empty parameter is 0; a sub-parameter form (38:2::r:g:b) or a word is not a code.
        let code = if raw.is_empty() { Some(0) } else { raw.parse::<i64>().ok() };
        match code {
            Some(38 | 48 | 58) => {
                // 38;5;n takes one more parameter and 38;2;r;g;b three.
                let skip = match codes.clone().next() {
                    Some("5") => 2,
                    Some("2") => 4,
                    _ => 1,
                };
                codes.by_ref().take(skip).for_each(drop);
            }
            Some(code) => style = apply_code(style, code),
            None => {}
        }
    }
    style
}

fn apply_code(mut style: Style, code: i64) -> Style {
    let hue = |base: i64| u8::try_from(code - base + 1).unwrap_or(0);
    match code {
        0 => return Style::default(),
        1 => style.bold = true,
        2 => style.dim = true,
        22 => (style.bold, style.dim) = (false, false),
        30..=37 => style.fg = hue(30),
        90..=97 => style.fg = hue(90),
        39 => style.fg = 0,
        _ => {}
    }
    style
}
