//! What a command line the strict rules refuse can still be seen to do. High when a readable word
//! names a high impact, whatever else is unreadable; medium when the unreadable part can itself
//! run or choose a command; nothing when it is only data. It labels a card and allows nothing.

use crate::risk::Level;
use crate::verbs;
use crate::words::{split, Command, Word};

/// Commands nested in commands past this depth are not followed.
const MAX_DEPTH: usize = 6;

pub(crate) fn read(command: &str) -> Level {
    line(command, 0)
}

pub(crate) fn line(command: &str, depth: usize) -> Level {
    if depth > MAX_DEPTH {
        return Level::Medium;
    }
    let parsed = split(command);
    let mut level = if parsed.broken { Level::Medium } else { Level::Unknown };
    for inner in &parsed.substitutions {
        level = level.max(Level::Medium).max(line(inner, depth + 1));
    }
    // Inside a `case`, a word that ends in `)` is a pattern, not a program.
    let mut cases = 0_usize;
    let mut moved = false;
    for simple in &parsed.commands {
        // After leaving for a directory outside, a relative write is outside too.
        if moved && verbs::changes(simple) {
            level = Level::High;
        }
        moved |= verbs::leaves(simple);
        match simple.words.first().map(|word| word.text.as_str()) {
            Some("case") => {
                cases += 1;
                continue;
            }
            Some("esac") => cases = cases.saturating_sub(1),
            // A pattern is one word; `(git push)` in an arm is not.
            _ if cases > 0 && simple.closes && simple.words.len() == 1 => continue,
            _ => {}
        }
        level = level.max(command_of(simple, depth));
    }
    level
}

/// Words that introduce a command without being one.
const KEYWORDS: [&str; 13] = ["if", "then", "else", "elif", "fi", "do", "done", "while", "until", "!", "{", "}", "coproc"];

/// Variables that change which program runs, or what a program runs.
fn chooses_programs(name: &str) -> bool {
    ["LD_", "DYLD_", "GIT_"].iter().any(|prefix| name.starts_with(prefix))
        || matches!(
            name,
            "PATH"
                | "IFS"
                | "BASH_ENV"
                | "ENV"
                | "SHELL"
                | "SHELLOPTS"
                | "BASHOPTS"
                | "PS4"
                | "PROMPT_COMMAND"
                | "ZDOTDIR"
                | "NODE_OPTIONS"
                | "PYTHONPATH"
                | "PYTHONSTARTUP"
                | "PYTHONHOME"
                | "PERL5OPT"
                | "PERL5LIB"
                | "RUBYOPT"
                | "GOFLAGS"
                | "EDITOR"
                | "VISUAL"
                | "PAGER"
        )
}

/// The name a word assigns, when it is an assignment.
fn assigned(word: &str) -> Option<&str> {
    let (name, _) = word.split_once('=')?;
    let name = name.strip_suffix('+').unwrap_or(name);
    let is_name = name.chars().next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
    is_name.then_some(name)
}

fn assignment_level(word: &Word) -> Level {
    match assigned(&word.text) {
        Some(name) if chooses_programs(name) => Level::Medium,
        _ => Level::Unknown,
    }
}

fn command_of(simple: &Command, depth: usize) -> Level {
    let mut level = simple.writes.iter().map(verbs::written).max().unwrap_or(Level::Unknown);
    let mut words = simple.words.as_slice();
    while let Some(first) = words.first() {
        if first.text == "function" && words.len() > 1 {
            words = &words[2..];
        } else if KEYWORDS.contains(&first.text.as_str()) {
            words = &words[1..];
        } else if assigned(&first.text).is_some() {
            level = level.max(assignment_level(first));
            words = &words[1..];
        } else {
            break;
        }
    }
    level.max(program(words, simple, depth))
}

/// The level of the program `words` starts, with what it is fed.
pub(crate) fn program(words: &[Word], simple: &Command, depth: usize) -> Level {
    let Some((first, args)) = words.split_first() else { return Level::Unknown };
    if matches!(first.text.as_str(), "for" | "select" | "case" | "esac" | "[" | "[[") {
        return Level::Unknown;
    }
    let text = first.text.as_str();
    // A program the shell picks, or one that only looks like another.
    let chosen = first.dynamic || first.glob || !text.is_ascii();
    let name = text.rsplit('/').next().unwrap_or(text).to_ascii_lowercase();
    let level = if chosen { Level::Medium } else { Level::Unknown };
    if depth > MAX_DEPTH {
        return Level::Medium;
    }
    // `$SUDO rm -r /`: what follows a program that is not known may be run by it.
    let after = if first.dynamic { program(args, simple, depth + 1) } else { Level::Unknown };
    level.max(after).max(verbs::of(&name, args, simple, depth))
}
