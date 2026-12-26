//! The character by character reading behind [`crate::words`].

use std::iter::Peekable;
use std::str::Chars;

use crate::heredoc::{expands, skip_quoted_cat};
use crate::words::{substitutions_of, Command, Line, Word};

/// What a redirection operator wants of the word after it.
#[derive(Clone, Copy)]
enum Target {
    Write,
    Read,
    HereString,
    HereDocument { indented: bool },
}

struct HereDocument {
    delimiter: String,
    indented: bool,
    expands: bool,
    command: usize,
}

pub(crate) struct Splitter<'a> {
    pub(crate) rest: Peekable<Chars<'a>>,
    pub(crate) line: Line,
    command: Command,
    word: Word,
    open: bool,
    quoted: bool,
    target: Option<Target>,
    waiting: Vec<HereDocument>,
    /// The word holds a `{`: kept here so that each comma need not look back for one.
    brace: bool,
    /// How much may still be read ahead for `$(cat <<'EOF'`.
    ahead: usize,
    /// How far inside other texts this one is.
    depth: usize,
}

impl<'a> Splitter<'a> {
    pub(crate) fn new(source: &'a str, depth: usize) -> Self {
        Self {
            rest: source.chars().peekable(),
            line: Line::default(),
            command: Command::default(),
            word: Word::default(),
            open: false,
            quoted: false,
            target: None,
            waiting: Vec::new(),
            brace: false,
            ahead: 2 * source.len() + 64,
            depth,
        }
    }

    fn push(&mut self, c: char) {
        self.open = true;
        self.word.text.push(c);
    }

    fn end_word(&mut self) {
        let word = std::mem::take(&mut self.word);
        self.brace = false;
        let (open, quoted) = (std::mem::take(&mut self.open), std::mem::take(&mut self.quoted));
        if !open {
            return;
        }
        match self.target.take() {
            None => self.command.words.push(word),
            Some(Target::Write) => self.command.writes.push(word),
            // The file is not read; a name the shell computes chooses what is.
            Some(Target::Read) => self.command.fed.push(Word { dynamic: word.dynamic, ..Word::default() }),
            Some(Target::HereString) => self.command.fed.push(word),
            Some(Target::HereDocument { indented }) => {
                self.waiting.push(HereDocument { delimiter: word.text, indented, expands: !quoted, command: self.line.commands.len() })
            }
        }
    }

    fn end_command(&mut self, piped_next: bool) {
        self.end_word();
        let used = !self.command.words.is_empty()
            || !self.command.writes.is_empty()
            || !self.command.fed.is_empty()
            || self.waiting.last().is_some_and(|doc| doc.command == self.line.commands.len());
        if used {
            self.line.commands.push(std::mem::take(&mut self.command));
        }
        self.command.piped |= piped_next;
    }

    /// The bodies of the here-documents of the line that just ended.
    fn here_documents(&mut self) {
        for document in std::mem::take(&mut self.waiting) {
            let mut body = String::new();
            loop {
                let mut text = String::new();
                let mut ended = true;
                for c in self.rest.by_ref() {
                    if c == '\n' {
                        ended = false;
                        break;
                    }
                    text.push(c);
                }
                let trimmed = if document.indented { text.trim_start_matches('\t') } else { text.as_str() };
                if trimmed == document.delimiter {
                    break;
                }
                body.push_str(&text);
                body.push('\n');
                if ended {
                    self.line.broken = true;
                    break;
                }
            }
            if document.expands {
                substitutions_of(&body, &mut self.line, self.depth);
            }
            if let Some(command) = self.line.commands.get_mut(document.command) {
                let dynamic = document.expands && expands(&body);
                command.fed.push(Word { text: body, dynamic, glob: false });
            }
        }
    }

    /// The text up to the `)` that closes what is open, quotes and nesting respected.
    fn parenthesised(&mut self) -> String {
        let mut depth = 1_usize;
        let mut quote = None;
        let mut text = String::new();
        while let Some(c) = self.rest.next() {
            match (quote, c) {
                (Some(open), c) if c == open => quote = None,
                (None | Some('"'), '\\') => {
                    text.push(c);
                    text.extend(self.rest.next());
                    continue;
                }
                (None, '\'' | '"') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => {
                    depth -= 1;
                    if depth == 0 {
                        return text;
                    }
                }
                _ => {}
            }
            text.push(c);
        }
        self.line.broken = true;
        text
    }

    fn until(&mut self, end: char) -> String {
        let mut text = String::new();
        while let Some(c) = self.rest.next() {
            if c == end {
                return text;
            }
            if c == '\\' {
                text.extend(self.rest.next());
            } else {
                text.push(c);
            }
        }
        self.line.broken = true;
        text
    }

    /// What follows a `$`.
    pub(crate) fn dollar(&mut self, quoted: bool) {
        match self.rest.peek().copied() {
            Some('(') => {
                self.rest.next();
                // `$(cat <<'EOF' …)` hands over a text and runs nothing that is in it.
                if !skip_quoted_cat(&mut self.rest, &mut self.ahead) {
                    let inner = self.parenthesised();
                    // `$(( ))` is arithmetic: only what it substitutes runs.
                    if inner.starts_with('(') && inner.ends_with(')') {
                        substitutions_of(&inner, &mut self.line, self.depth);
                    } else {
                        self.line.substitutions.push(inner);
                    }
                }
            }
            Some('{') => {
                self.rest.next();
                let inner = self.until('}');
                substitutions_of(&inner, &mut self.line, self.depth);
            }
            Some('\'') if !quoted => {
                self.rest.next();
                self.ansi_quoted();
                return;
            }
            Some(c) if c.is_ascii_alphanumeric() || "_@*#?$!-".contains(c) => {}
            _ => {
                self.push('$');
                return;
            }
        }
        self.word.dynamic = true;
        self.push('$');
    }

    /// The rest of `$'…'`. `$'\x72m'` spells what it likes: a word with an escape is unknown.
    fn ansi_quoted(&mut self) {
        self.quoted = true;
        self.open = true;
        while let Some(c) = self.rest.next() {
            match c {
                '\'' => return,
                '\\' => {
                    self.word.dynamic = true;
                    self.push(c);
                    if let Some(next) = self.rest.next() {
                        self.push(next);
                    }
                }
                c => self.push(c),
            }
        }
        self.line.broken = true;
    }

    pub(crate) fn backquoted(&mut self) {
        let inner = self.until('`');
        self.line.substitutions.push(inner);
        self.word.dynamic = true;
        self.push('$');
    }

    fn double_quoted(&mut self) {
        while let Some(c) = self.rest.next() {
            match c {
                '"' => return,
                '$' => self.dollar(true),
                '`' => self.backquoted(),
                '\\' => match self.rest.next() {
                    Some('\n') => {}
                    Some(next @ ('"' | '\\' | '$' | '`')) => self.push(next),
                    Some(next) => {
                        self.push('\\');
                        self.push(next);
                    }
                    None => break,
                },
                c => self.push(c),
            }
        }
        self.line.broken = true;
    }

    fn redirect(&mut self, first: char) {
        // A number before the operator is the descriptor, not a word.
        if !self.quoted && !self.word.text.is_empty() && self.word.text.bytes().all(|b| b.is_ascii_digit()) {
            self.word = Word::default();
            self.open = false;
        }
        self.end_word();
        if self.rest.next_if_eq(&'(').is_some() {
            let inner = self.parenthesised();
            self.line.substitutions.push(inner);
            self.word.dynamic = true;
            self.push('$');
            return;
        }
        self.target = Some(if first == '>' {
            while self.rest.next_if(|c| matches!(c, '>' | '|')).is_some() {}
            // `>&2` duplicates a descriptor and writes no file.
            if self.rest.next_if_eq(&'&').is_some() && self.rest.next_if(|c| c.is_ascii_digit() || *c == '-').is_some() {
                return;
            }
            Target::Write
        } else if self.rest.next_if_eq(&'<').is_some() {
            if self.rest.next_if_eq(&'<').is_some() {
                Target::HereString
            } else {
                Target::HereDocument { indented: self.rest.next_if_eq(&'-').is_some() }
            }
        } else if self.rest.next_if_eq(&'&').is_some() {
            self.rest.next();
            return;
        } else {
            Target::Read
        });
    }

    pub(crate) fn run(&mut self) {
        while let Some(c) = self.rest.next() {
            match c {
                ' ' | '\t' => self.end_word(),
                '\n' => {
                    self.end_command(false);
                    self.here_documents();
                }
                '#' if !self.open => while self.rest.next_if(|c| *c != '\n').is_some() {},
                ';' => self.end_command(false),
                '&' if self.rest.peek() == Some(&'>') => self.end_word(),
                '&' => {
                    self.rest.next_if_eq(&'&');
                    self.end_command(false);
                }
                '|' => {
                    let or = self.rest.next_if_eq(&'|').is_some();
                    self.rest.next_if_eq(&'&');
                    self.end_command(!or);
                }
                // `((x <<= 1))` is arithmetic: its `<<` starts no here-document.
                '(' if !self.open && self.rest.peek() == Some(&'(') && self.command.words.iter().all(|w| w.text == "for") => {
                    let inner = self.parenthesised();
                    if inner.ends_with(')') {
                        substitutions_of(&inner, &mut self.line, self.depth);
                    } else {
                        self.line.substitutions.push(inner);
                    }
                }
                '(' => self.end_command(false),
                ')' => {
                    self.end_word();
                    self.command.closes = true;
                    self.end_command(false);
                    self.command.closes = false;
                }
                '<' | '>' => self.redirect(c),
                '\'' => {
                    self.open = true;
                    self.quoted = true;
                    let inner = self.until_single();
                    self.word.text.push_str(&inner);
                }
                '"' => {
                    self.open = true;
                    self.quoted = true;
                    self.double_quoted();
                }
                '\\' => match self.rest.next() {
                    Some('\n') | None => {}
                    Some(next) => {
                        self.quoted = true;
                        self.push(next);
                    }
                },
                '$' => self.dollar(false),
                '`' => self.backquoted(),
                c => {
                    self.brace |= c == '{';
                    self.word.glob |= matches!(c, '*' | '?' | '[') || (c == ',' && self.brace);
                    self.push(c);
                }
            }
        }
        self.end_command(false);
        if !self.waiting.is_empty() {
            self.line.broken = true;
        }
    }

    /// The rest of a single-quoted word, where nothing is special.
    fn until_single(&mut self) -> String {
        let mut text = String::new();
        for c in self.rest.by_ref() {
            if c == '\'' {
                return text;
            }
            text.push(c);
        }
        self.line.broken = true;
        text
    }
}
