//! What a shell script does, as far as it matters for whose an address in its output is: the
//! `gh pr create` commands that print there, and whether all else that can print there is known
//! to print no address.
//!
//! Callers: `created`.

use super::{ADDRESS, DEPTH};

/// The deepest a substitution inside a substitution is followed.
const LEVELS: usize = 32;
const MAX_WORDS: usize = 64;

/// What a script does, as far as it matters for whose an address in its output is.
#[derive(Default)]
pub(super) struct Tally {
    pub(super) creations: usize,
    /// Something that is not understood may have printed to the output.
    pub(super) unknown: bool,
}

/// One level of the script: the words of the command being read, and whether a double quote of
/// this level is open.
#[derive(Default)]
struct Frame {
    words: Vec<String>,
    word: Option<String>,
    quoted: bool,
    backtick: bool,
    parens: usize,
    /// The next word is what a redirection names, not a word of the command.
    target: bool,
    /// The command's standard output goes to a file.
    redirected: bool,
    /// A substitution: what its commands print is a word, not output.
    captured: bool,
    /// The command reads what the one before it printed.
    piped: bool,
    /// A word of the command was written with an escape.
    escaped: bool,
}

impl Frame {
    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }

    fn end_word(&mut self) {
        let Some(word) = self.word.take() else { return };
        if std::mem::take(&mut self.target) {
            // `>/dev/stderr` and its like are still the output.
            self.redirected &= !word.starts_with("/dev/") || word == "/dev/null";
        } else if self.words.len() < MAX_WORDS {
            self.words.push(word);
        }
    }

    /// `>` was read: what stands before it may name the descriptor.
    fn redirect(&mut self, chars: &mut Chars<'_>) {
        let digits = self.word.as_ref().is_some_and(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()));
        let stdout = !digits || self.word.as_deref() == Some("1");
        if digits {
            self.word = None;
        }
        self.end_word();
        let _ = chars.next_if(|c| *c == '>' || *c == '|');
        if chars.next_if_eq(&'&').is_some() {
            // `2>&1` and `>&2` name a descriptor; `>&file` sends both to the file.
            let mut descriptor = false;
            while chars.next_if(|c| c.is_ascii_digit() || *c == '-').is_some() {
                descriptor = true;
            }
            if descriptor {
                return;
            }
        }
        self.redirected |= stdout;
        self.target = true;
    }

    fn end_command(&mut self, depth: usize, tally: &mut Tally) {
        self.end_word();
        let words = std::mem::take(&mut self.words);
        let redirected = std::mem::take(&mut self.redirected);
        let escaped = std::mem::take(&mut self.escaped);
        self.target = false;
        if words.is_empty() {
            return;
        }
        let piped = std::mem::take(&mut self.piped);
        if !self.captured && !redirected {
            runs(&words, piped, escaped, depth, tally);
        }
    }
}

/// Tallies one command that prints to the output, as its words; a shell's script is read in turn.
fn runs(words: &[String], piped: bool, escaped: bool, depth: usize, tally: &mut Tally) {
    let assignment = |word: &str| {
        word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    };
    let keywords = ["then", "do", "else", "elif", "if", "while", "until", "fi", "done", "!", "{", "}"];
    let wrappers = ["time", "env", "command", "exec", "nohup", "timeout"];
    let mut rest = words.iter().map(String::as_str).skip_while(|word| {
        // The last is the time given to `timeout`.
        assignment(word) || keywords.contains(word) || wrappers.contains(word) || word.trim_end_matches(['s', 'm']).parse::<u32>().is_ok()
    });
    let Some(program) = rest.next() else { return };
    let program = program.rsplit('/').next().unwrap_or_default();
    let args: Vec<&str> = rest.collect();
    match program {
        "bash" | "sh" | "zsh" | "dash" => {
            let mut flags = args.iter().skip_while(|word| !(word.starts_with('-') && !word.starts_with("--") && word.contains('c')));
            flags.next();
            match flags.next() {
                Some(script) => {
                    let inner = read(script, depth + 1);
                    tally.creations += inner.creations;
                    tally.unknown |= inner.unknown;
                }
                None => tally.unknown = true,
            }
        }
        "gh" => {
            let named = operands(&args, &["-R", "--repo"]);
            let dry = args.iter().any(|arg| ["--help", "-h", "--dry-run", "--web", "-w"].contains(arg));
            if matches!(named[..], ["pr", "create" | "new", ..]) && !dry {
                tally.creations += 1;
            } else {
                tally.unknown = true;
            }
        }
        _ => tally.unknown |= !prints_no_address(program, &args, piped, escaped),
    }
}

/// The words that are not flags; `valued` are the flags that take the word after them.
fn operands<'a>(args: &[&'a str], valued: &[&str]) -> Vec<&'a str> {
    let mut words = args.iter();
    let mut out = Vec::new();
    while let Some(word) = words.next() {
        if valued.contains(word) {
            words.next();
        } else if !word.starts_with('-') {
            out.push(*word);
        }
    }
    out
}

/// Whether the command is one of the few known to put no line with an address on the output.
/// Everything else may, so a program is added here only when that is certain.
fn prints_no_address(program: &str, args: &[&str], piped: bool, escaped: bool) -> bool {
    let plain = |arg: &&str| !arg.contains(ADDRESS) && !arg.contains(['$', '`', '%', '\\']);
    match program {
        "cd" | "true" | "false" | ":" | "sleep" | "mkdir" | "rm" | "test" | "[" | "[[" => true,
        // Only a status that is written and is not zero says the script failed.
        "exit" | "return" => args.first().is_some_and(|status| status.parse::<u32>().is_ok_and(|status| status != 0)),
        // Without a name to set, both list what is set.
        "export" => !args.is_empty() && !args.iter().any(|arg| arg.starts_with('-')),
        "set" => args.first().is_some_and(|arg| arg.starts_with(['-', '+'])),
        "echo" | "printf" => !escaped && args.iter().all(plain),
        // As a filter of what comes through a pipe, they print nothing of their own.
        "cat" => piped && operands(args, &[]).is_empty(),
        "tail" | "head" => piped && operands(args, &["-n", "-c"]).iter().all(|arg| arg.bytes().all(|b| b.is_ascii_digit() || b == b'+')),
        "grep" => {
            let reads = args.iter().any(|arg| ["-e", "-f", "-r", "-R", "--"].iter().any(|flag| arg.starts_with(flag)));
            piped && !reads && operands(args, &["-m", "-A", "-B", "-C"]).len() <= 1
        }
        "git" => matches!(
            operands(args, &["-C", "-c"]).first(),
            Some(&("add" | "commit" | "push" | "checkout" | "switch" | "fetch" | "rebase" | "branch"))
        ),
        _ => false,
    }
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// The delimiter of the here-document whose `<<` was just read, and whether it was `<<-`.
fn delimiter(chars: &mut Chars<'_>) -> (String, bool) {
    let tabs = chars.next_if_eq(&'-').is_some();
    while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
    let mut word = String::new();
    while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !";&|()<>".contains(*c)) {
        if !"'\"\\".contains(c) {
            word.push(c);
        }
    }
    (word, tabs)
}

/// Reads past the lines of a here-document, up to the line that is its delimiter.
fn skip_document(chars: &mut Chars<'_>, (delimiter, tabs): &(String, bool)) {
    while chars.peek().is_some() {
        let line: String = chars.by_ref().take_while(|c| *c != '\n').collect();
        let line = if *tabs { line.trim_start_matches('\t') } else { line.as_str() };
        if line == delimiter {
            break;
        }
    }
}

/// Reads past `((…))`, whose first two were just read.
fn skip_arithmetic(chars: &mut Chars<'_>) {
    let mut open = 2_usize;
    while open > 0 {
        match chars.next() {
            Some('(') => open += 1,
            Some(')') => open -= 1,
            Some(_) => {}
            None => return,
        }
    }
}

/// Reads a small part of the shell: quotes, substitutions, arithmetic, comments, redirections and
/// here-documents, so that a text which only says the words does not count.
pub(super) fn read(script: &str, depth: usize) -> Tally {
    let mut tally = Tally::default();
    if depth > DEPTH {
        tally.unknown = true;
        return tally;
    }
    let mut frames = vec![Frame::default()];
    let mut here: Vec<(String, bool)> = Vec::new();
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        let levels = frames.len();
        let Some(frame) = frames.last_mut() else { break };
        match c {
            '\\' => {
                if let Some(next) = chars.next().filter(|next| *next != '\n') {
                    frame.escaped = true;
                    frame.push(next);
                }
            }
            // `$'…'`, in which a backslash also takes a quote along.
            '$' if !frame.quoted && chars.next_if_eq(&'\'').is_some() => {
                frame.word.get_or_insert_default();
                frame.escaped = true;
                while let Some(next) = chars.next().filter(|next| *next != '\'') {
                    let next = if next == '\\' { chars.next() } else { Some(next) };
                    next.into_iter().for_each(|next| frame.push(next));
                }
            }
            '$' if chars.next_if_eq(&'(').is_some() => {
                if chars.next_if_eq(&'(').is_some() {
                    frame.push('0');
                    skip_arithmetic(&mut chars);
                } else if levels >= LEVELS {
                    tally.unknown = true;
                    return tally;
                } else {
                    frame.push('$');
                    frames.push(Frame { captured: true, ..Frame::default() });
                }
            }
            // A back quote opens a level and the next one closes it.
            '`' if frame.backtick => {
                frame.end_command(depth, &mut tally);
                frames.pop();
            }
            '`' => {
                if levels >= LEVELS {
                    tally.unknown = true;
                    return tally;
                }
                frame.push('$');
                frames.push(Frame { backtick: true, captured: true, ..Frame::default() });
            }
            '"' => {
                frame.quoted = !frame.quoted;
                frame.word.get_or_insert_default();
            }
            _ if frame.quoted => frame.push(c),
            '\'' => {
                frame.word.get_or_insert_default();
                chars.by_ref().take_while(|next| *next != '\'').for_each(|next| frame.push(next));
            }
            '#' if frame.word.is_none() => while chars.next_if(|next| *next != '\n').is_some() {},
            '<' if chars.next_if_eq(&'<').is_some() => {
                // What it reads is the document, not the pipe.
                frame.piped = false;
                if chars.next_if_eq(&'<').is_none() {
                    here.push(delimiter(&mut chars));
                }
            }
            '>' => frame.redirect(&mut chars),
            ' ' | '\t' | '\r' => frame.end_word(),
            '(' if frame.word.is_none() && chars.next_if_eq(&'(').is_some() => skip_arithmetic(&mut chars),
            '(' => {
                frame.end_command(depth, &mut tally);
                frame.parens += 1;
            }
            ')' => {
                frame.end_command(depth, &mut tally);
                if frame.parens > 0 {
                    frame.parens -= 1;
                } else if levels > 1 && !frame.backtick {
                    frames.pop();
                }
            }
            // `&>file`: the `>` that follows does the rest.
            '&' if chars.peek() == Some(&'>') => frame.end_word(),
            '&' if chars.next_if_eq(&'&').is_some() => frame.end_command(depth, &mut tally),
            '|' => {
                frame.end_command(depth, &mut tally);
                if chars.next_if_eq(&'|').is_none() {
                    let _ = chars.next_if_eq(&'&');
                    frame.piped = true;
                }
            }
            ';' | '&' => frame.end_command(depth, &mut tally),
            '\n' => {
                frame.end_command(depth, &mut tally);
                for delimiter in here.drain(..) {
                    skip_document(&mut chars, &delimiter);
                }
            }
            other => frame.push(other),
        }
    }
    frames.iter_mut().for_each(|frame| frame.end_command(depth, &mut tally));
    tally
}
