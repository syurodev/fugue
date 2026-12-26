//! A lenient split of a command line into the words of its simple commands, for the risk label
//! only. Where the strict rules refuse a line, this looks into what it can: expansions make a word
//! unknown, substitutions and here-documents are set aside to be read on their own.

use crate::splitter::Splitter;

/// Texts inside texts past this depth are not followed.
const MAX_NESTING: usize = 8;

#[derive(Default, Clone)]
pub(crate) struct Word {
    /// The word as far as it is written; an expansion stays as `$`.
    pub(crate) text: String,
    /// What runs is not what is written.
    pub(crate) dynamic: bool,
    /// It holds an unquoted pattern, which the shell turns into file names.
    pub(crate) glob: bool,
}

#[derive(Default)]
pub(crate) struct Command {
    pub(crate) words: Vec<Word>,
    /// Targets of output redirections.
    pub(crate) writes: Vec<Word>,
    /// Another command's output is its input.
    pub(crate) piped: bool,
    /// Here-documents and here-strings fed to it.
    pub(crate) fed: Vec<Word>,
    /// It ends in `)`, as the pattern of a `case` does.
    pub(crate) closes: bool,
}

#[derive(Default)]
pub(crate) struct Line {
    pub(crate) commands: Vec<Command>,
    /// What `$( )`, backticks and process substitutions run.
    pub(crate) substitutions: Vec<String>,
    /// A quote, a substitution or a here-document does not end.
    pub(crate) broken: bool,
}

/// Only the substitutions of a text that is not itself run, such as a here-document.
pub(crate) fn substitutions_of(text: &str, line: &mut Line, depth: usize) {
    // A vendor writes the text: unbounded nesting would end the process.
    if depth >= MAX_NESTING {
        line.broken = true;
        return;
    }
    let mut inside = Splitter::new(text, depth + 1);
    while let Some(c) = inside.rest.next() {
        match c {
            '\\' => {
                inside.rest.next();
            }
            '$' if inside.rest.peek() == Some(&'(') => inside.dollar(true),
            '`' => inside.backquoted(),
            _ => {}
        }
    }
    line.substitutions.append(&mut inside.line.substitutions);
    line.broken |= inside.line.broken;
}

pub(crate) fn split(source: &str) -> Line {
    let mut all = Splitter::new(source, 0);
    all.run();
    all.line
}
