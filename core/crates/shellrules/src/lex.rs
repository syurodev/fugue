//! The strict reader of a command line. It reads only what has one meaning in `sh`, `bash` and
//! `zsh`; anything else is refused.

use crate::{MAX_COMMAND_BYTES, MAX_SIMPLE_COMMANDS};

/// A word after quotes are removed.
#[derive(Default)]
pub(crate) struct Word {
    pub text: String,
    /// It holds an unquoted `*`, `?` or `[`, so the shell may replace it.
    pub glob: bool,
    /// A backslash inside double quotes was dropped, as the Go host drops it and a shell does not.
    pub altered: bool,
    /// Part of it was quoted or escaped.
    pub quoted: bool,
}

#[derive(Default)]
pub(crate) struct Segment {
    pub raw: String,
    pub words: Vec<Word>,
    /// Targets of output redirections.
    pub redirects: Vec<Word>,
    pub input_redirect: bool,
    /// Followed by `|` or `|&`.
    pub piped_to: bool,
}

impl Segment {
    fn is_empty(&self) -> bool {
        self.words.is_empty() && self.redirects.is_empty() && !self.input_redirect
    }
}

struct Reader<'a> {
    src: &'a str,
    pos: usize,
}

/// A command line it cannot read.
pub(crate) struct Refused;

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, want: char) -> bool {
        let found = self.peek() == Some(want);
        if found {
            self.pos += want.len_utf8();
        }
        found
    }

    fn skip_blanks(&mut self) {
        while self.eat(' ') || self.eat('\t') {}
    }

    /// Only blanks are left of this command. The Go host trims them first, which would leave the
    /// backslash of an escaped blank alone.
    fn at_command_end(&self) -> bool {
        matches!(self.src[self.pos..].trim_start_matches([' ', '\t']).chars().next(), None | Some('\n' | ';' | '|' | '&'))
    }

    /// Reads the word at the position; `None` when there is none.
    fn word(&mut self) -> Result<Option<Word>, Refused> {
        let start = self.pos;
        let mut word = Word::default();
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' => break,
                '$' | '`' | '(' | ')' | '{' | '}' => return Err(Refused),
                // A comment, or in zsh the path of a command.
                '#' | '=' if self.pos == start => return Err(Refused),
                _ => {}
            }
            self.bump();
            match c {
                '\'' => self.single(&mut word)?,
                '"' => self.double(&mut word)?,
                '\\' => match self.bump() {
                    Some(next) if next.is_ascii_graphic() || (next == ' ' && !self.at_command_end()) => {
                        word.quoted = true;
                        word.text.push(next);
                    }
                    _ => return Err(Refused),
                },
                _ if !c.is_ascii() => return Err(Refused),
                _ => {
                    word.glob |= matches!(c, '*' | '?' | '[');
                    word.text.push(c);
                }
            }
        }
        if self.pos == start {
            return Ok(None);
        }
        // The `[` command and its `]`.
        if word.text == "[" {
            word.glob = false;
        }
        Ok(Some(word))
    }

    fn single(&mut self, word: &mut Word) -> Result<(), Refused> {
        word.quoted = true;
        loop {
            match self.bump() {
                Some('\'') => return Ok(()),
                Some(c) => word.text.push(c),
                None => return Err(Refused),
            }
        }
    }

    fn double(&mut self, word: &mut Word) -> Result<(), Refused> {
        word.quoted = true;
        loop {
            match self.bump() {
                Some('"') => return Ok(()),
                Some('$' | '`') | None => return Err(Refused),
                Some('\\') => match self.bump() {
                    Some('\n') | None => return Err(Refused),
                    Some(c) => {
                        word.altered |= !matches!(c, '"' | '\\' | '$' | '`');
                        word.text.push(c);
                    }
                },
                Some(c) => word.text.push(c),
            }
        }
    }

    /// Reads a redirection, the position after its first `<` or `>`.
    fn redirect(&mut self, first: char, segment: &mut Segment) -> Result<(), Refused> {
        let output = first == '>';
        if output {
            // `>|&` redirects differently in zsh.
            // `>>&` is one operator in zsh and two in others.
            let appends = self.eat('>');
            if (appends || self.eat('|')) && self.peek() == Some('&') {
                return Err(Refused);
            }
        } else if matches!(self.peek(), Some('<' | '>')) {
            return Err(Refused);
        }
        // zsh reads `!` after an output operator as part of it, not as the start of the target.
        if output && self.peek() == Some('!') {
            return Err(Refused);
        }
        if self.eat('&') {
            if output && self.peek() == Some('!') {
                return Err(Refused);
            }
            let start = self.pos;
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.pos += 1;
            }
            if self.pos == start {
                self.eat('-');
            }
            if self.pos > start {
                // A shell fed from another descriptor reads what is not on the line.
                segment.input_redirect |= !output;
                return match self.peek() {
                    None | Some(' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>') => Ok(()),
                    _ => Err(Refused),
                };
            }
            // bash joins `>& -word` into "close the descriptor" and an argument `word`.
            self.skip_blanks();
            if self.peek() == Some('-') {
                return Err(Refused);
            }
        }
        self.target(output, segment)
    }

    fn target(&mut self, output: bool, segment: &mut Segment) -> Result<(), Refused> {
        self.skip_blanks();
        let target = self.word()?.ok_or(Refused)?;
        if !output {
            if matches!(self.peek(), Some('<' | '>')) {
                return Err(Refused);
            }
            segment.input_redirect = true;
            return Ok(());
        }
        // The Go host reads `>a<b` as one target: refused rather than read two ways.
        if target.glob || target.altered || target.text.contains(['$', '`']) || matches!(self.peek(), Some('<' | '>')) {
            return Err(Refused);
        }
        segment.redirects.push(target);
        Ok(())
    }
}

/// Splits a command line into its simple commands.
pub(crate) fn lex(command: &str) -> Result<Vec<Segment>, Refused> {
    if command.len() > MAX_COMMAND_BYTES || command.chars().any(|c| c.is_control() && c != '\t' && c != '\n') {
        return Err(Refused);
    }
    let mut reader = Reader { src: command, pos: 0 };
    let mut done: Vec<Segment> = Vec::new();
    let mut segment = Segment::default();
    let mut start = 0;
    // After `|`, `&&` or `||` a command must follow.
    let mut wanting = false;
    loop {
        reader.skip_blanks();
        let at = reader.pos;
        let Some(c) = reader.peek() else {
            break;
        };
        match c {
            // bash redirects both streams; sh runs what comes before in the background and reads
            // what follows the redirection as a command.
            '&' if reader.src[at..].starts_with("&>") => return Err(Refused),
            '\n' | ';' | '|' | '&' => {
                reader.bump();
                if segment.is_empty() {
                    // Blank lines, also after an operator that wants a command.
                    if c != '\n' {
                        return Err(Refused);
                    }
                    start = reader.pos;
                    continue;
                }
                let mut joins = false;
                match c {
                    '|' if reader.eat('|') => joins = true,
                    '|' => {
                        reader.eat('&');
                        segment.piped_to = true;
                        joins = true;
                    }
                    '&' => joins = reader.eat('&'),
                    _ => {}
                }
                wanting = joins;
                segment.raw = reader.src[start..at].trim().to_owned();
                done.push(std::mem::take(&mut segment));
                start = reader.pos;
            }
            '<' | '>' => {
                reader.bump();
                reader.redirect(c, &mut segment)?;
            }
            _ => {
                let word = reader.word()?.ok_or(Refused)?;
                let fd = !word.quoted && word.text.bytes().all(|b| b.is_ascii_digit());
                if !(fd && matches!(reader.peek(), Some('<' | '>'))) {
                    segment.words.push(word);
                } else if word.text.len() > 1 {
                    // dash takes one digit as a descriptor and leaves longer numbers as words.
                    return Err(Refused);
                }
            }
        }
        if done.len() > MAX_SIMPLE_COMMANDS {
            return Err(Refused);
        }
    }
    if !segment.is_empty() {
        segment.raw = reader.src[start..].trim().to_owned();
        done.push(segment);
    } else if wanting {
        return Err(Refused);
    }
    if done.len() > MAX_SIMPLE_COMMANDS {
        return Err(Refused);
    }
    Ok(done)
}
