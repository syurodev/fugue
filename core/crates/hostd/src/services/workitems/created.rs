//! Which pull requests a finished shell call created (FUG-685). The command and its output are
//! untrusted text: only a script that itself runs `gh pr create` counts, and of its output only a
//! whole line that is the address of a request on github.com.
//!
//! Callers: `session_pulls` and `gh::session`.

/// The tools whose calls are read: Claude's shell and Codex's.
pub(super) const TOOLS: [&str; 2] = ["Bash", "commandExecution"];
/// The most bytes of a command that are read.
pub(super) const INPUT_BYTES: usize = 64 * 1024;
/// The last bytes of an output that are read: `gh` prints the address at the end.
pub(super) const OUTPUT_BYTES: usize = 64 * 1024;
/// The deepest a script inside a script is read.
const DEPTH: usize = 3;
/// The deepest a substitution inside a substitution is followed.
const LEVELS: usize = 32;
const MAX_WORDS: usize = 64;
const MAX_OWNER_BYTES: usize = 39;
const MAX_NAME_BYTES: usize = 100;
const ADDRESS: &str = "https://github.com/";

/// The repository and number of `line` when it is exactly the address of a pull request.
pub(super) fn address(line: &str) -> Option<(String, i64)> {
    let mut parts = line.strip_prefix(ADDRESS)?.split('/');
    let (owner, name, pull, number) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let part = |text: &str, limit: usize| {
        let plain = text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        !text.is_empty() && text.len() <= limit && text != "." && text != ".." && plain
    };
    let digits = !number.starts_with('0') && number.bytes().all(|b| b.is_ascii_digit());
    let whole = parts.next().is_none() && pull == "pull" && digits;
    let number = number.parse::<i32>().ok()?;
    (whole && part(owner, MAX_OWNER_BYTES) && part(name, MAX_NAME_BYTES)).then(|| (format!("{owner}/{name}"), i64::from(number)))
}

/// The end of `text`, from a whole line.
pub(super) fn tail(text: &str) -> &str {
    let mut from = text.len().saturating_sub(OUTPUT_BYTES);
    if from == 0 {
        return text;
    }
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let cut = &text[from..];
    cut.find('\n').map_or("", |at| &cut[at + 1..])
}

/// The script a call of `tool` ran, from its stored input.
fn script(tool: &str, input: &str) -> Option<String> {
    if input.len() > INPUT_BYTES {
        return None;
    }
    let json: Option<serde_json::Value> = serde_json::from_str(input).ok();
    match json.as_ref().and_then(|json| json.get("command")) {
        Some(serde_json::Value::String(text)) => Some(text.clone()),
        // Already split into words: the script of `bash -lc` is one of them.
        Some(serde_json::Value::Array(words)) => {
            let shell = words.iter().position(|word| word.as_str().is_some_and(|word| word.starts_with('-') && word.ends_with('c')))?;
            words.get(shell + 1)?.as_str().map(str::to_owned)
        }
        _ => (tool == "commandExecution").then(|| input.to_owned()),
    }
}

/// The pull requests the call created, in the order printed. None when the output names more
/// addresses than the script creates: which are its own cannot be told then.
pub(super) fn created(tool: &str, input: &str, output: &str) -> Vec<(String, i64)> {
    if !TOOLS.contains(&tool) {
        return Vec::new();
    }
    let creations = script(tool, input).map_or(0, |script| creations(&script, 0));
    if creations == 0 {
        return Vec::new();
    }
    let mut found: Vec<(String, i64)> = Vec::new();
    let mut before = "";
    for line in tail(output).lines().map(str::trim_end) {
        // What `gh` says of a request that was there already.
        if let Some(named) = address(line).filter(|_| !before.ends_with("already exists:")) {
            if !found.contains(&named) {
                found.push(named);
            }
        }
        if !line.is_empty() {
            before = line;
        }
        if found.len() > creations {
            return Vec::new();
        }
    }
    found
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
}

impl Frame {
    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }

    fn end_word(&mut self) {
        if let Some(word) = self.word.take() {
            if self.words.len() < MAX_WORDS {
                self.words.push(word);
            }
        }
    }

    fn end_command(&mut self, depth: usize) -> usize {
        self.end_word();
        runs(&std::mem::take(&mut self.words), depth)
    }
}

/// How many pull requests one command, as its words, creates; a shell's script is read in turn.
fn runs(words: &[String], depth: usize) -> usize {
    let assignment = |word: &str| {
        word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    };
    let prefix = ["then", "do", "else", "elif", "if", "while", "until", "!", "{", "time", "env", "command", "exec", "nohup", "timeout"];
    let mut rest = words.iter().map(String::as_str).skip_while(|word| {
        // The last is the time given to `timeout`.
        assignment(word) || prefix.contains(word) || word.trim_end_matches(['s', 'm']).parse::<u32>().is_ok()
    });
    let Some(program) = rest.next() else { return 0 };
    match program.rsplit('/').next().unwrap_or_default() {
        "bash" | "sh" | "zsh" | "dash" => {
            let mut flags = rest.skip_while(|word| !(word.starts_with('-') && !word.starts_with("--") && word.contains('c')));
            flags.next();
            flags.next().map_or(0, |script| creations(script, depth + 1))
        }
        "gh" => {
            let args: Vec<&str> = rest.collect();
            let mut named = Vec::new();
            let mut words = args.iter();
            while let Some(word) = words.next() {
                match *word {
                    "-R" | "--repo" => drop(words.next()),
                    flag if flag.starts_with('-') => {}
                    other => named.push(other),
                }
                if named.len() == 2 {
                    break;
                }
            }
            let dry = args.iter().any(|arg| ["--help", "-h", "--dry-run", "--web", "-w"].contains(arg));
            usize::from(matches!(named[..], ["pr", "create" | "new"]) && !dry)
        }
        _ => 0,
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

/// How many commands of `script` run `gh pr create`. A small reading of the shell: quotes,
/// substitutions, comments and here-documents, so that a text which only says the words does not
/// count.
pub(super) fn creations(script: &str, depth: usize) -> usize {
    if depth > DEPTH {
        return 0;
    }
    let mut found = 0;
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
            '$' if chars.next_if_eq(&'(').is_some() => {
                if levels >= LEVELS {
                    return found;
                }
                frames.push(Frame::default());
            }
            // A back quote opens a level and the next one closes it.
            '`' if frame.backtick => {
                found += frame.end_command(depth);
                frames.pop();
            }
            '`' => {
                if levels >= LEVELS {
                    return found;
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
            ' ' | '\t' | '\r' => frame.end_word(),
            '(' => {
                found += frame.end_command(depth);
                frame.parens += 1;
            }
            ')' => {
                found += frame.end_command(depth);
                if frame.parens > 0 {
                    frame.parens -= 1;
                } else if levels > 1 && !frame.backtick {
                    frames.pop();
                }
            }
            ';' | '&' | '|' => found += frame.end_command(depth),
            '\n' => {
                found += frame.end_command(depth);
                for delimiter in here.drain(..) {
                    skip_document(&mut chars, &delimiter);
                }
            }
            other => frame.push(other),
        }
    }
    found + frames.iter_mut().map(|frame| frame.end_command(depth)).sum::<usize>()
}

#[cfg(test)]
#[path = "tests/created.rs"]
mod tests;
