//! The two things about here-documents the label needs: whether the shell changes the text of
//! one, and `$(cat <<'EOF' … EOF)`, the way a long text is handed to a command.

use std::iter::Peekable;
use std::str::Chars;

/// Whether the shell would change the text of an unquoted here-document.
pub(crate) fn expands(body: &str) -> bool {
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '`' => return true,
            '$' if chars.peek().is_some_and(|n| n.is_ascii_alphanumeric() || "_{(@*#?$!-".contains(*n)) => return true,
            _ => {}
        }
    }
    false
}

struct Ahead<'a, 'b> {
    rest: Peekable<Chars<'a>>,
    /// What may still be read ahead: it keeps many unfinished ones from each reading to the end.
    budget: &'b mut usize,
}

impl Ahead<'_, '_> {
    fn next(&mut self) -> Option<char> {
        *self.budget = self.budget.checked_sub(1)?;
        self.rest.next()
    }

    fn blanks(&mut self) {
        while self.rest.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
    }

    fn take(&mut self, wanted: &str) -> Option<()> {
        wanted.chars().try_for_each(|c| (self.next()? == c).then_some(()))
    }

    fn line(&mut self) -> Option<String> {
        let mut line = String::new();
        loop {
            match self.next()? {
                '\n' => return Some(line),
                c => line.push(c),
            }
        }
    }

    /// `cat`, a here-document with a quoted delimiter, and the closing `)`; nothing else.
    fn quoted_cat(&mut self) -> Option<()> {
        self.blanks();
        self.take("cat")?;
        self.blanks();
        self.take("<<")?;
        let indented = self.rest.next_if_eq(&'-').is_some();
        self.blanks();
        let quote = self.next()?;
        let mut delimiter = String::new();
        match quote {
            '\'' | '"' => loop {
                match self.next()? {
                    c if c == quote => break,
                    // In double quotes a backslash may be dropped from the delimiter.
                    '\n' | '\\' => return None,
                    c => delimiter.push(c),
                }
            },
            '\\' => {
                while let Some(c) = self.rest.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    delimiter.push(c);
                }
            }
            _ => return None,
        }
        self.blanks();
        self.take("\n")?;
        if delimiter.is_empty() {
            return None;
        }
        loop {
            let line = self.line()?;
            let line = if indented { line.trim_start_matches('\t') } else { line.as_str() };
            if line == delimiter {
                break;
            }
            // bash ends the text at `EOF)` too, and runs what follows.
            if line.starts_with(&delimiter) {
                return None;
            }
        }
        while self.rest.next_if(|c| matches!(c, ' ' | '\t' | '\n')).is_some() {}
        self.take(")")
    }
}

/// Reads past the rest of a `$(` that is exactly `cat` of a quoted here-document, or leaves
/// `rest` where it is.
pub(crate) fn skip_quoted_cat(rest: &mut Peekable<Chars<'_>>, budget: &mut usize) -> bool {
    let mut ahead = Ahead { rest: rest.clone(), budget };
    let found = ahead.quoted_cat().is_some();
    if found {
        *rest = ahead.rest;
    }
    found
}
