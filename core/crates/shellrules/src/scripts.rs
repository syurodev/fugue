//! Reading `sed` and `awk` programs far enough to know that they only filter text. What cannot be
//! read is opaque.

use std::iter::Peekable;
use std::str::Chars;

use crate::lex::Word;
use crate::programs::long_option;

/// A `sed` command line: where its scripts are, the files it reads and whether it rewrites them.
pub(crate) struct Sed<'a> {
    /// The argument that holds each script, and the script.
    pub scripts: Vec<(usize, &'a str)>,
    pub files: Vec<&'a str>,
    pub in_place: bool,
    /// A script comes from a file.
    pub from_file: bool,
    /// The word after a bare `-i`, `-I` or `-l` is read differently by GNU and BSD `sed`.
    pub two_readings: bool,
}

/// Whether the word after a bare `-i` is one BSD `sed` would hardly take as a suffix.
fn no_suffix(word: &str) -> bool {
    let mut chars = word.chars();
    match chars.next() {
        None | Some('-' | '/' | '$') => true,
        Some('s' | 'y') => chars.next().is_some_and(|c| c.is_ascii_punctuation()),
        Some(first) => first.is_ascii_digit() && !word.chars().all(|c| c.is_ascii_digit()),
    }
}

/// Reads the options of GNU `sed`, and the empty suffix BSD takes as a word after `-i`.
pub(crate) fn sed_line<'a>(args: &[&'a str]) -> Sed<'a> {
    let mut out = Sed { scripts: Vec::new(), files: Vec::new(), in_place: false, from_file: false, two_readings: false };
    let mut operands: Vec<(usize, &str)> = Vec::new();
    let mut explicit = false;
    let mut options = true;
    let mut rest = args.iter().copied().enumerate().peekable();
    while let Some((i, text)) = rest.next() {
        if options && text == "--" {
            options = false;
        } else if options && text.starts_with("--") {
            out.from_file |= long_option(text, "--file", 4);
            out.in_place |= long_option(text, "--in-place", 3);
            if long_option(text, "--expression", 3) {
                explicit = true;
                match text.split_once('=') {
                    Some((_, script)) => out.scripts.push((i, script)),
                    None => out.scripts.extend(rest.next()),
                }
            } else if long_option(text, "--line-length", 3) && !text.contains('=') {
                rest.next();
            }
        } else if options && text.len() > 1 && text.starts_with('-') {
            for (at, letter) in text.char_indices().skip(1) {
                let attached = &text[at + letter.len_utf8()..];
                match letter {
                    'f' => out.from_file = true,
                    'e' => {
                        explicit = true;
                        if attached.is_empty() {
                            out.scripts.extend(rest.next());
                        } else {
                            out.scripts.push((i, attached));
                        }
                    }
                    // The rest of the word is the backup suffix.
                    'i' | 'I' => {
                        out.in_place = true;
                        if attached.is_empty() {
                            out.two_readings |= !rest.peek().is_some_and(|(_, word)| no_suffix(word));
                            rest.next_if(|(_, word)| word.is_empty());
                        }
                    }
                    'l' => {
                        if attached.is_empty() {
                            let length = rest.next();
                            out.two_readings |= !length.is_some_and(|(_, w)| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()));
                        }
                    }
                    _ => continue,
                }
                break;
            }
        } else {
            operands.push((i, text));
        }
    }
    let mut operands = operands.into_iter();
    if !explicit {
        out.scripts.extend(operands.next());
    }
    out.files = operands.map(|(_, file)| file).collect();
    out
}

/// Whether some `sed` program on the line may run a command or write a file.
pub(crate) fn sed_is_opaque(args: &[Word]) -> bool {
    let texts: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
    let sed = sed_line(&texts);
    sed.from_file || sed.two_readings || sed.scripts.iter().any(|&(i, script)| args[i].glob || args[i].altered || sed_runs(script))
}

/// The text of `a`, `i` and `c`, which a backslash continues on the next line.
fn skip_text(chars: &mut Peekable<Chars<'_>>) {
    let mut escaped = false;
    for c in chars.by_ref() {
        if c == '\n' && !escaped {
            break;
        }
        escaped = c == '\\' && !escaped;
    }
}

/// Reads a replacement or a `y` list up to the next unescaped `end`; false when there is none.
fn skip_past(chars: &mut Peekable<Chars<'_>>, end: char) -> bool {
    while let Some(c) = chars.next() {
        if c == end {
            return true;
        }
        if c == '\n' {
            return false;
        }
        if c == '\\' {
            chars.next();
        }
    }
    false
}

/// Reads a regular expression up to `end`, which inside a bracket does not end it. False for
/// what is not certainly read as GNU `sed` reads it.
fn skip_regex(chars: &mut Peekable<Chars<'_>>, end: char) -> bool {
    while let Some(c) = chars.next() {
        match c {
            _ if c == end => return true,
            '\n' => return false,
            // `\c` takes the next character, whatever it is.
            '\\' => {
                if matches!(chars.next(), None | Some('c')) {
                    return false;
                }
            }
            '[' if matches!(end, ']' | '^' | ':' | '=' | '.') || !skip_bracket(chars) => return false,
            _ => {}
        }
    }
    false
}

/// The rest of a bracket expression, after its `[`.
fn skip_bracket(chars: &mut Peekable<Chars<'_>>) -> bool {
    chars.next_if_eq(&'^');
    chars.next_if_eq(&']');
    while let Some(c) = chars.next() {
        match c {
            ']' => return true,
            '\n' => return false,
            // A backslash is a character here, but not to the reader that looks for `end`.
            '\\' => match chars.next() {
                Some(next) if !matches!(next, '[' | ']' | '\n') => {}
                _ => return false,
            },
            '[' => {
                let Some(kind) = chars.next_if(|c| matches!(c, ':' | '=' | '.')) else {
                    continue;
                };
                let mut previous = ' ';
                loop {
                    match chars.next() {
                        None | Some('\n' | '\\') => return false,
                        Some(']') if previous == kind => break,
                        Some(c) => previous = c,
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether the script holds `e`, `w` or `W`, a `s` flag that does the same, or anything this
/// reader does not know.
fn sed_runs(script: &str) -> bool {
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' | ';' | '{' | '}' | '!' | ',' | '+' | '~' | '$' | '0'..='9' | 'I' | 'M' => {}
            '/' => {
                if !skip_regex(&mut chars, '/') {
                    return true;
                }
            }
            '\\' => match chars.next() {
                Some(end) if end != '\n' && skip_regex(&mut chars, end) => {}
                _ => return true,
            },
            's' | 'y' => {
                let Some(end) = chars.next().filter(|end| !matches!(end, '\\' | '\n')) else {
                    return true;
                };
                let first = if c == 's' { skip_regex(&mut chars, end) } else { skip_past(&mut chars, end) };
                if !first || !skip_past(&mut chars, end) {
                    return true;
                }
                while let Some(&flag) = chars.peek() {
                    match flag {
                        'g' | 'p' | 'i' | 'I' | 'm' | 'M' | '0'..='9' => {
                            chars.next();
                        }
                        ' ' | '\t' | '\n' | ';' | '}' | '#' => break,
                        _ => return true,
                    }
                }
            }
            'a' | 'i' | 'c' => skip_text(&mut chars),
            // A file name and a comment end at the first newline.
            'r' | 'R' | '#' => while chars.next_if(|&c| c != '\n').is_some() {},
            // Some versions end a label at a blank and read a command after it.
            'b' | 't' | 'T' | ':' => {
                while chars.next_if(|&c| c == ' ' || c == '\t').is_some() {}
                while chars.next_if(|&c| !matches!(c, ';' | ' ' | '\t' | '\n')).is_some() {}
            }
            'd' | 'D' | 'g' | 'G' | 'h' | 'H' | 'n' | 'N' | 'p' | 'P' | 'x' | 'z' | '=' | 'F' | 'l' | 'L' | 'q' | 'Q' => {
                while chars.next_if(|&c| c == ' ' || c.is_ascii_digit()).is_some() {}
                if !matches!(chars.peek(), None | Some('\t' | '\n' | ';' | '}' | '#')) {
                    return true;
                }
            }
            _ => return true,
        }
    }
    false
}

/// `awk` program text that calls out, pipes, or loads code. `||` is only a logical or.
fn awk_runs(program: &str) -> bool {
    let program = program.replace("||", " ");
    program.contains("system") || program.contains(['|', '@']) || program.contains("getline") || writes_far(&program)
}

/// An output redirection to a string that names a place outside: `> "/..."`, `"~..."`, `".."`.
fn writes_far(program: &str) -> bool {
    program.split('>').skip(1).any(|after| {
        let after = after.trim_start_matches([' ', '\t', '\n', '(', '\\']);
        after.strip_prefix('"').is_some_and(|text| {
            let sink = ["/dev/null\"", "/dev/stderr\"", "/dev/stdout\""].iter().any(|sink| text.starts_with(sink));
            !sink && (text.starts_with(['/', '~']) || text.starts_with(".."))
        })
    })
}

/// Whether the `awk` program may run a command, or is not all on the command line.
pub(crate) fn awk_is_opaque(args: &[Word]) -> bool {
    let mut programs: Vec<&str> = Vec::new();
    // A program word the shell may replace cannot be read.
    let mut hidden = false;
    let mut operand: Option<&Word> = None;
    let mut explicit = false;
    let mut rest = args.iter();
    while let Some(word) = rest.next() {
        let text = word.text.as_str();
        if text == "--" {
            operand = operand.or_else(|| rest.next());
            break;
        }
        if operand.is_some() {
            break;
        }
        if text.starts_with("--") {
            let (name, value) = text.split_once('=').map_or((text, None), |(name, value)| (name, Some(value)));
            match name {
                "--field-separator" | "--assign" => {
                    if value.is_none() {
                        rest.next();
                    }
                }
                "--source" => {
                    explicit = true;
                    match value {
                        Some(value) => {
                            hidden |= word.glob || word.altered;
                            programs.push(value);
                        }
                        None => {
                            if let Some(next) = rest.next() {
                                hidden |= next.glob || next.altered;
                                programs.push(&next.text);
                            }
                        }
                    }
                }
                "--posix" | "--traditional" | "--re-interval" | "--characters-as-bytes" | "--sandbox" => {}
                _ => return true,
            }
        } else if text.len() > 1 && text.starts_with('-') {
            let mut letters = text.chars();
            letters.next();
            let letter = letters.next().unwrap_or_default();
            let attached = letters.as_str();
            match letter {
                'F' | 'v' => {
                    if attached.is_empty() {
                        rest.next();
                    }
                }
                'e' => {
                    explicit = true;
                    if !attached.is_empty() {
                        hidden |= word.glob || word.altered;
                        programs.push(attached);
                    } else if let Some(next) = rest.next() {
                        hidden |= next.glob || next.altered;
                        programs.push(&next.text);
                    }
                }
                'b' | 'c' | 'n' | 'M' | 'N' | 'O' | 'P' | 'r' | 's' | 'S' | 't' if attached.is_empty() => {}
                _ => return true,
            }
        } else {
            operand = Some(word);
        }
    }
    if !explicit {
        hidden |= operand.is_some_and(|w| w.glob || w.altered);
        programs.extend(operand.map(|w| w.text.as_str()));
    }
    hidden || programs.iter().any(|program| awk_runs(program))
}
