//! What a shell script does, as far as it matters for whose an address in its output is: the
//! `gh pr create` commands it runs, and what else in it could print an address.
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
    /// It may end well though a creation failed or never ran: something other than `&&` joins the
    /// rest to it, or `||` stands before it.
    pub(super) unsure: bool,
    /// It runs a command that could print an address itself.
    pub(super) loose: bool,
    /// A `||` was read.
    or_seen: bool,
    /// Something other than `&&` was read after a creation.
    parted: bool,
    /// Nothing was run since the last `&&`, so a line break does not end it.
    continued: bool,
}

impl Tally {
    fn part(&mut self) {
        self.parted |= self.creations > 0;
    }

    fn ran(&mut self, creations: usize) {
        self.unsure |= self.parted || creations > 0 && self.or_seen;
        self.creations += creations;
    }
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
}

impl Frame {
    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }

    fn end_word(&mut self) {
        if let Some(word) = self.word.take() {
            if !std::mem::take(&mut self.target) && self.words.len() < MAX_WORDS {
                self.words.push(word);
            }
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
        self.target = false;
        if !words.is_empty() {
            tally.continued = false;
            runs(&words, redirected, depth, tally);
        }
    }
}

/// Tallies one command, as its words; a shell's script is read in turn.
fn runs(words: &[String], redirected: bool, depth: usize, tally: &mut Tally) {
    let assignment = |word: &str| {
        word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    };
    let prefix = ["then", "do", "else", "elif", "if", "while", "until", "!", "{", "time", "env", "command", "exec", "nohup", "timeout"];
    let mut rest = words.iter().map(String::as_str).skip_while(|word| {
        // The last is the time given to `timeout`.
        assignment(word) || prefix.contains(word) || word.trim_end_matches(['s', 'm']).parse::<u32>().is_ok()
    });
    let Some(program) = rest.next() else { return tally.ran(0) };
    let program = program.rsplit('/').next().unwrap_or_default();
    let args: Vec<&str> = rest.collect();
    let mut creations = 0;
    let quiet = match program {
        "bash" | "sh" | "zsh" | "dash" => {
            let mut flags = args.iter().skip_while(|word| !(word.starts_with('-') && !word.starts_with("--") && word.contains('c')));
            flags.next();
            flags.next().is_some_and(|script| {
                let inner = read(script, depth + 1);
                tally.unsure |= inner.unsure;
                tally.loose |= inner.loose;
                creations = inner.creations;
                true
            })
        }
        "gh" => {
            let named = operands(&args, &["-R", "--repo"]);
            let creates = matches!(named[..], ["pr", "create" | "new", ..]);
            let dry = args.iter().any(|arg| ["--help", "-h", "--dry-run", "--web", "-w"].contains(arg));
            creations = usize::from(creates && !dry && !redirected);
            creates
        }
        _ => cannot_print_an_address(program, &args),
    };
    tally.loose |= !quiet && !redirected;
    tally.ran(creations);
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

/// Whether the command is one of those that cannot put a line with an address on the output.
fn cannot_print_an_address(program: &str, args: &[&str]) -> bool {
    match program {
        "cd" | "true" | "false" | ":" | "exit" | "return" | "sleep" | "export" | "set" | "unset" | "test" | "[" | "[[" | "fi" | "done"
        | "esac" | "}" | "mkdir" | "rm" | "cp" | "mv" | "touch" | "chmod" | "tee" => true,
        "echo" | "printf" => !args.iter().any(|arg| arg.contains(ADDRESS)),
        // As a filter of what comes through a pipe, they print nothing of their own.
        "cat" => operands(args, &[]).is_empty(),
        "tail" | "head" => operands(args, &["-n", "-c"]).iter().all(|arg| arg.bytes().all(|b| b.is_ascii_digit() || b == b'+')),
        "grep" => operands(args, &["-m", "-A", "-B", "-C"]).len() <= 1,
        "git" => matches!(
            operands(args, &["-C", "-c"]).first(),
            Some(&("add" | "commit" | "push" | "checkout" | "switch" | "fetch" | "rebase" | "branch"))
        ),
        _ => false,
    }
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// The delimiter of the here-document whose `<<` was just read.
fn delimiter(chars: &mut Chars<'_>) -> String {
    let _ = chars.next_if_eq(&'-');
    while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
    let mut word = String::new();
    while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !";&|()<>".contains(*c)) {
        if !"'\"\\".contains(c) {
            word.push(c);
        }
    }
    word
}

/// Reads past the lines of a here-document, up to the line that is its delimiter.
fn skip_document(chars: &mut Chars<'_>, delimiter: &str) {
    while chars.peek().is_some() {
        let line: String = chars.by_ref().take_while(|c| *c != '\n').collect();
        if line.trim_start_matches('\t').trim_end() == delimiter {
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
        tally.loose = true;
        return tally;
    }
    let mut frames = vec![Frame::default()];
    let mut here: Vec<String> = Vec::new();
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        let levels = frames.len();
        let Some(frame) = frames.last_mut() else { break };
        match c {
            '\\' => {
                if let Some(next) = chars.next().filter(|next| *next != '\n') {
                    frame.push(next);
                }
            }
            // `$'…'`, in which a backslash also takes a quote along.
            '$' if !frame.quoted && chars.next_if_eq(&'\'').is_some() => {
                frame.word.get_or_insert_default();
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
                    tally.loose = true;
                    return tally;
                } else {
                    frames.push(Frame::default());
                }
            }
            // A back quote opens a level and the next one closes it.
            '`' if frame.backtick => {
                frame.end_command(depth, &mut tally);
                frames.pop();
            }
            '`' => {
                if levels >= LEVELS {
                    tally.loose = true;
                    return tally;
                }
                frames.push(Frame { backtick: true, ..Frame::default() });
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
            '&' if chars.next_if_eq(&'&').is_some() => {
                frame.end_command(depth, &mut tally);
                tally.continued = true;
            }
            '|' => {
                frame.end_command(depth, &mut tally);
                tally.or_seen |= chars.next_if_eq(&'|').is_some();
                let _ = chars.next_if_eq(&'&');
                tally.part();
            }
            ';' | '&' => {
                frame.end_command(depth, &mut tally);
                tally.part();
            }
            '\n' => {
                frame.end_command(depth, &mut tally);
                if !tally.continued {
                    tally.part();
                }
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
