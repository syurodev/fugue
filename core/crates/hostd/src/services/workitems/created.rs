//! Which pull requests a finished shell call may have created (FUG-685). The command and its output
//! are untrusted text and are not interpreted: a call whose command names `gh pr create` gives the
//! addresses of requests that stand on a line of their own in its output. Which of them it created
//! is for GitHub to say (`session_pulls::read`).
//!
//! Callers: `session_pulls` and `gh::session`.

use fugue_transcript::{Content, Item, Kind, Metadata};

/// The tools whose calls are read: Claude's shell and Codex's.
pub(super) const TOOLS: [&str; 2] = ["Bash", "commandExecution"];
/// The words a command holds when it may create a request.
pub(super) const CREATE: &str = "gh pr create";
/// The words a command holds when it may move the state of a request.
const CHANGES: [&str; 4] = ["gh pr merge", "gh pr close", "gh pr reopen", "gh pr ready"];
/// The code of the notice a vendor sends when a session's code change moved.
const CHANGE_NOTICE: &str = "code_change_published";
/// The most bytes of a command that are read.
pub(super) const INPUT_BYTES: usize = 64 * 1024;
/// The last bytes of an output that are read: `gh` prints the address at the end.
pub(super) const OUTPUT_BYTES: usize = 64 * 1024;
/// The most requests of one call that are asked about: the last it printed.
const MAX_OF_A_CALL: usize = 4;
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

/// Whether the item says that the state of a request of its session may have moved: a finished call that names a
/// command which moves it, or the vendor's notice of a code change. Which did is for GitHub to say.
pub(super) fn moves_state(item: &Item) -> bool {
    match (item.kind, &item.content, &item.metadata) {
        (Kind::Notice, _, Some(Metadata::Notice(meta))) => meta.code == CHANGE_NOTICE,
        (Kind::ToolCall, Some(Content::ToolCall(call)), Some(Metadata::ToolCall(meta))) => {
            let tool = meta.tool_name.as_str();
            // Looked at before the input is parsed: this is the path that stores events.
            let may = call.input.contains("gh pr ") || call.input.contains("\\u");
            let names = |script: String| CHANGES.iter().any(|words| script.contains(words));
            meta.status == "succeeded" && TOOLS.contains(&tool) && may && script(tool, &call.input).is_some_and(names)
        }
        _ => false,
    }
}

/// The requests the call may have created, in the order printed.
pub(super) fn candidates(tool: &str, input: &str, output: &str) -> Vec<(String, i64)> {
    if !TOOLS.contains(&tool) || !script(tool, input).is_some_and(|script| script.contains(CREATE)) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for named in tail(output).lines().rev().filter_map(|line| address(line.trim_end())) {
        if found.len() == MAX_OF_A_CALL {
            break;
        }
        if !found.contains(&named) {
            found.push(named);
        }
    }
    found.reverse();
    found
}

#[cfg(test)]
#[path = "tests/created.rs"]
mod tests;
