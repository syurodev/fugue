//! Which pull requests a finished shell call created (FUG-685). The command and its output are
//! untrusted text: only a script that itself runs `gh pr create` counts, and of its output only a
//! whole line that is the address of a request on github.com. Nothing is linked unless all else
//! the script prints to its output is understood to hold no address: missing one is better than a
//! wrong one, and the branch rule may still find it.
//!
//! Callers: `session_pulls` and `gh::session`.

mod shell;

use shell::read;

/// The tools whose calls are read: Claude's shell and Codex's.
pub(super) const TOOLS: [&str; 2] = ["Bash", "commandExecution"];
/// The most bytes of a command that are read.
pub(super) const INPUT_BYTES: usize = 64 * 1024;
/// The last bytes of an output that are read: `gh` prints the address at the end.
pub(super) const OUTPUT_BYTES: usize = 64 * 1024;
/// The deepest a script inside a script is read.
const DEPTH: usize = 3;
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

/// The pull requests the call created, in the order printed. None when which are its own cannot
/// be told: the output names more addresses than the script creates, or the script also runs
/// something that is not known to print none.
pub(super) fn created(tool: &str, input: &str, output: &str) -> Vec<(String, i64)> {
    if !TOOLS.contains(&tool) {
        return Vec::new();
    }
    let Some(tally) = script(tool, input).map(|script| read(&script, 0)) else { return Vec::new() };
    if tally.creations == 0 || tally.unknown {
        return Vec::new();
    }
    let (mut found, mut there) = (Vec::new(), Vec::new());
    let mut before = "";
    for line in tail(output).lines().map(str::trim_end) {
        if let Some(named) = address(line) {
            // What `gh` says of a request that was there already: it counts nowhere in the output.
            if before.ends_with("already exists:") {
                there.push(named);
            } else if !found.contains(&named) {
                found.push(named);
            }
        }
        if !line.is_empty() {
            before = line;
        }
        if found.len() > tally.creations + there.len() {
            return Vec::new();
        }
    }
    found.retain(|named| !there.contains(named));
    if found.len() > tally.creations {
        return Vec::new();
    }
    found
}

#[cfg(test)]
#[path = "tests/created.rs"]
mod tests;
