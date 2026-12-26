//! What the words of a simple command mean: assignments, wrapper programs, and programs whose
//! work the rules cannot see.

use crate::lex::{Refused, Segment, Word};
use crate::programs;
use crate::Command;

/// A simple command and what the rules need to know beyond [`Command`].
pub(crate) struct Parsed {
    pub command: Command,
    /// It runs under `nice`, `sudo` or another wrapper.
    pub wrapped: bool,
    pub privileged: bool,
    /// A word is one the shell may replace, or one the Go host reads differently.
    pub unclear: bool,
    /// An argument the shell may replace.
    pub glob_args: bool,
    /// A shell or interpreter with no program file: what it runs comes from its input.
    pub reads_input: bool,
    pub input_redirect: bool,
    /// Sets or exports a variable.
    pub assigns: bool,
}

/// Words that are syntax, not programs, in some shell.
const RESERVED: &[&str] = &[
    "!",
    "-",
    "[[",
    "]]",
    "if",
    "then",
    "else",
    "elif",
    "fi",
    "for",
    "while",
    "until",
    "do",
    "done",
    "case",
    "esac",
    "in",
    "select",
    "function",
    "coproc",
    "repeat",
    "foreach",
    "end",
    "noglob",
    "nocorrect",
    "always",
];

/// The last path element, as Go's `filepath.Base`.
pub(crate) fn base_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit('/').next() {
        Some("") | None if path.is_empty() => ".",
        Some("") | None => "/",
        Some(last) => last,
    }
}

pub(crate) fn is_assignment(word: &str) -> bool {
    let Some((key, _)) = word.split_once('=') else {
        return false;
    };
    let key = key.strip_suffix('+').unwrap_or(key);
    !key.is_empty() && key.chars().enumerate().all(|(i, c)| c == '_' || c.is_alphabetic() || (i > 0 && c.is_numeric()))
}

/// A wrapper program: the options that take a value, those that take none, and the operands
/// before the wrapped command.
struct Wrapper {
    valued: &'static [&'static str],
    bare: &'static [&'static str],
    operands: usize,
}

fn wrapper(base: &str) -> Option<Wrapper> {
    let (valued, bare, operands): (&[&str], &[&str], usize) = match base {
        "command" => (&[], &["-p", "-v", "-V"], 0),
        "nohup" => (&[], &[], 0),
        "setsid" => (&[], &["-c", "-f", "-w", "--ctty", "--fork", "--wait"], 0),
        // GNU time's format and output options write what they are given to a file: not listed.
        "time" => (&[], &["-p", "-v"], 0),
        "nice" => (&["-n", "--adjustment"], &[], 0),
        // `-i` and `-s` start a shell, `-D` and `-R` move the command elsewhere: not listed.
        "sudo" => (
            &["-u", "-g", "-h", "-p", "-C", "-T", "-r", "-t", "-U", "--user", "--group"],
            &["-n", "-E", "-H", "-k", "-b", "-S", "-A", "-P"],
            0,
        ),
        "doas" => (&["-u", "-C"], &["-n", "-L"], 0),
        "timeout" => (&["-s", "-k", "--signal", "--kill-after"], &["-v", "--verbose", "--preserve-status", "--foreground"], 1),
        "exec" => (&["-a"], &["-c", "-l"], 0),
        "stdbuf" => (&["-i", "-o", "-e", "--input", "--output", "--error"], &[], 0),
        "ionice" => (&["-c", "-n", "-p", "-P", "-u"], &["-t"], 0),
        "chrt" => (&[], &["-f", "-r", "-b", "-i", "-o", "-a", "-m", "-v"], 1),
        "env" => (&["-u", "--unset"], &["-i", "--ignore-environment", "-0", "--null", "-v", "-"], 0),
        _ => return None,
    };
    Some(Wrapper { valued, bare, operands })
}

/// Whether `base` is a program whose words another program runs.
pub(crate) fn is_wrapper(base: &str) -> bool {
    wrapper(base).is_some()
}

/// An option written with its value attached: `-o0`, `--signal=KILL`, `nice -5`.
fn attached(base: &str, spec: &Wrapper, word: &str) -> bool {
    if base == "nice" && word.len() > 1 && word[1..].bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    spec.valued.iter().any(|flag| {
        if flag.starts_with("--") {
            word.strip_prefix(flag).is_some_and(|rest| rest.starts_with('='))
        } else {
            word.len() > flag.len() && word.starts_with(flag)
        }
    })
}

/// Takes the wrapper's own words off the front of `words`, moving assignments to `env`.
fn unwrap_one(base: &str, spec: &Wrapper, words: &mut Vec<Word>, env: &mut Vec<String>) -> Result<(), Refused> {
    // `env` and `sudo` set whatever name stands before `=`, also after `--`.
    let any_name = matches!(base, "env" | "sudo");
    let assignment = |text: &str| if any_name { !text.starts_with('-') && text.contains('=') } else { is_assignment(text) };
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let text = word.text.as_str();
        if text == "--" {
            at += 1;
            while any_name && words.get(at).is_some_and(|word| assignment(&word.text)) {
                env.push(words[at].text.clone());
                at += 1;
            }
            break;
        }
        if assignment(text) {
            env.push(text.to_owned());
        } else if !text.starts_with('-') {
            break;
        } else if spec.valued.contains(&text) {
            at += 1;
            if at >= words.len() {
                return Err(Refused);
            }
        } else if !spec.bare.contains(&text) && !attached(base, spec, text) {
            return Err(Refused);
        }
        at += 1;
    }
    at += spec.operands;
    // A word the shell may replace can become more words than it looks, or none.
    if at >= words.len() || words[..at].iter().any(|word| word.glob || word.altered) {
        return Err(Refused);
    }
    words.drain(..at);
    Ok(())
}

fn declares(base: &str) -> bool {
    matches!(base, "export" | "declare" | "typeset" | "local" | "readonly")
}

/// Reads one segment into a command.
pub(crate) fn parse(segment: Segment) -> Result<Parsed, Refused> {
    let Segment { raw, mut words, redirects, input_redirect, piped_to } = segment;
    let mut env = Vec::new();
    let assigned = words.iter().take_while(|word| is_assignment(&word.text)).count();
    env.extend(words.drain(..assigned).map(|word| word.text));
    let (mut wrapped, mut privileged) = (false, false);
    while let Some(first) = words.first() {
        if first.glob || first.altered {
            return Err(Refused);
        }
        let base = base_name(&first.text).to_ascii_lowercase();
        let Some(spec) = wrapper(&base) else {
            break;
        };
        privileged |= base == "sudo" || base == "doas";
        wrapped = true;
        words.remove(0);
        // A wrapper left with no command is refused, as in Go.
        unwrap_one(&base, &spec, &mut words, &mut env)?;
    }
    let mut unclear = words.iter().chain(&redirects).any(|word| word.altered);
    let glob_args = words.iter().skip(1).any(|word| word.glob);
    unclear |= glob_args;
    if words.first().is_some_and(|first| first.text.starts_with('-')) || programs::hides_script(&words) {
        return Err(Refused);
    }
    let mut texts: Vec<String> = words.into_iter().map(|word| word.text).collect();
    let name = if texts.is_empty() { String::new() } else { texts.remove(0) };
    let base = if name.is_empty() { String::new() } else { base_name(&name).to_owned() };
    let lower = base.to_ascii_lowercase();
    if name.starts_with('$') || RESERVED.contains(&name.as_str()) || programs::is_opaque(&name, &lower, &texts) {
        return Err(Refused);
    }
    let assigns = !env.is_empty() || (declares(&lower) && !texts.is_empty()) || programs::sets_variables(&lower, &texts);
    Ok(Parsed {
        reads_input: programs::reads_program(&lower, &texts),
        input_redirect,
        command: Command { raw, name, base, args: texts, env, redirects: redirects.into_iter().map(|w| w.text).collect(), piped_to },
        wrapped,
        privileged,
        unclear,
        glob_args,
        assigns,
    })
}
