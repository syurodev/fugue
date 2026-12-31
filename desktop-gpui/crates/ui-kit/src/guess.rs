//! The language of a fenced block that names none (FUG-716): a few strict rules over a bounded part of the code. A wrong
//! guess is worse than none, so prose, logs, tables, trees and command output are given no language.

/// The most of a block that is read.
pub(crate) const READ: usize = 16 * 1024;

/// The tag of the language `code` is plainly written in.
pub(crate) fn language(code: &str) -> Option<&'static str> {
    let cut = code.len() > READ;
    let mut end = code.len().min(READ);
    while !code.is_char_boundary(end) {
        end -= 1;
    }
    let mut part = code.get(..end).unwrap_or_default();
    if cut {
        // A line cut in the middle says nothing.
        part = part.rsplit_once('\n').map_or("", |(whole, _)| whole);
    }
    let first = part.lines().map(str::trim).find(|line| !line.is_empty())?;
    if diff(part) {
        Some("diff")
    } else if !cut && json(part) {
        Some("json")
    } else if let Some(markup) = markup(first, part, cut) {
        Some(markup)
    } else if sql(part) {
        Some("sql")
    } else if yaml(part) {
        Some("yaml")
    } else {
        shell(part).then_some("bash")
    }
}

fn filled(code: &str) -> impl Iterator<Item = &str> {
    code.lines().filter(|line| !line.trim().is_empty())
}

/// A hunk header, `git diff`'s first line, or the pair of file lines, at the start.
fn diff(code: &str) -> bool {
    let mut lines = filled(code);
    let first = lines.next().unwrap_or_default();
    let hunk = |line: &str| line.strip_prefix("@@ -").is_some_and(|rest| rest.contains(" +") && rest.contains(" @@"));
    first.starts_with("diff --git ") || hunk(first) || first.starts_with("--- ") && lines.next().is_some_and(|l| l.starts_with("+++ "))
}

/// A whole object, or an array of objects or texts: `[1]` and `[INFO]` are not.
fn json(code: &str) -> bool {
    use serde_json::Value;
    let code = code.trim();
    if !code.starts_with(['{', '[']) {
        return false;
    }
    match serde_json::from_str(code) {
        Ok(Value::Object(_)) => true,
        Ok(Value::Array(items)) => items.iter().any(|item| item.is_object() || item.is_string()),
        _ => false,
    }
}

/// The name of the tag a line opens with.
fn tag_name(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('<')?;
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))?;
    let (name, after) = rest.split_at(end);
    let tag_like = name.starts_with(|c: char| c.is_ascii_alphabetic()) && after.starts_with([' ', '>', '/']) && !after.starts_with("//");
    tag_like.then_some(name)
}

/// A document that says what it is, or one whose first tag is closed at its end.
fn markup(first: &str, code: &str, cut: bool) -> Option<&'static str> {
    let lower = first.to_ascii_lowercase();
    if lower.starts_with("<?xml ") {
        return Some("xml");
    }
    if lower.starts_with("<!doctype html") || lower.starts_with("<html") {
        return Some("html");
    }
    let name = tag_name(first)?;
    let last = filled(code).last()?.trim();
    let closed = last.ends_with(&format!("</{name}>")) || last == first && first.ends_with("/>");
    if cut || !closed {
        return None;
    }
    // A fragment of anything else may be XML, a component of a script or a placeholder: no name.
    HTML.contains(&name).then_some("html")
}

/// The elements of HTML, and `svg`.
#[rustfmt::skip]
const HTML: [&str; 113] = [
    "a", "abbr", "address", "area", "article", "aside", "audio", "b", "base", "bdi", "bdo", "blockquote", "body", "br",
    "button", "canvas", "caption", "cite", "code", "col", "colgroup", "data", "datalist", "dd", "del", "details", "dfn",
    "dialog", "div", "dl", "dt", "em", "embed", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3",
    "h4", "h5", "h6", "head", "header", "hgroup", "hr", "html", "i", "iframe", "img", "input", "ins", "kbd", "label",
    "legend", "li", "link", "main", "map", "mark", "menu", "meta", "meter", "nav", "noscript", "object", "ol",
    "optgroup", "option", "output", "p", "picture", "pre", "progress", "q", "rp", "rt", "ruby", "s", "samp", "script",
    "search", "section", "select", "slot", "small", "source", "span", "strong", "style", "sub", "summary", "sup", "svg",
    "table", "tbody", "td", "template", "textarea", "tfoot", "th", "thead", "time", "title", "tr", "track", "u", "ul",
    "var", "video", "wbr",
];

/// A statement that starts as one does. In small letters it must also end with `;`, or it may be a sentence.
fn sql(code: &str) -> bool {
    let lines: Vec<&str> = filled(code).map(str::trim).filter(|line| !line.starts_with("--")).collect();
    let text = lines.join(" ");
    let upper = text.to_ascii_uppercase();
    let has = |start: &str, then: &str| upper.starts_with(start) && upper.contains(then);
    let shaped = has("SELECT ", " FROM ")
        || has("INSERT INTO ", " VALUES")
        || has("UPDATE ", " SET ") && upper.contains('=')
        || upper.starts_with("DELETE FROM ")
        || ["CREATE TABLE ", "CREATE INDEX ", "CREATE UNIQUE INDEX ", "CREATE VIEW ", "ALTER TABLE ", "DROP TABLE "]
            .iter()
            .any(|start| upper.starts_with(start))
        || has("WITH ", " AS (") && upper.contains("SELECT ");
    let word = text.split(' ').next().unwrap_or_default();
    let shouted = word.bytes().all(|b| b.is_ascii_uppercase());
    let small = word.bytes().all(|b| b.is_ascii_lowercase());
    shaped && (shouted || small && text.ends_with(';'))
}

/// A mapping's key: one word, then `:` and a space or the end.
fn key_of(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    let word = !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    let starts = key.starts_with(|c: char| c.is_ascii_alphabetic());
    (word && starts && (value.is_empty() || value.starts_with(' '))).then_some((key, value.trim()))
}

/// Every line a key, an item or what continues one, with a sign that it is a document and not a list of facts: it
/// starts with `---`, or a small-lettered key holds an indented block.
fn yaml(code: &str) -> bool {
    let lines: Vec<&str> = filled(code).filter(|line| !line.trim_start().starts_with('#')).collect();
    if lines.len() < 2 {
        return false;
    }
    let mut nested = false;
    // The indent of a key or item whose value is below it.
    let mut open: Option<usize> = None;
    let mut block: Option<usize> = None;
    for line in &lines {
        let text = line.trim_start_matches(' ');
        let indent = line.len() - text.len();
        if block.is_some_and(|at| indent > at) {
            continue;
        }
        block = None;
        if text == "---" {
            continue;
        }
        let item = text.strip_prefix("- ").or((text == "-").then_some(""));
        let entry = item.unwrap_or(text);
        let key = key_of(entry);
        if key.is_none() && item.is_none() {
            return false;
        }
        if key.is_some_and(|(key, _)| key.starts_with(|c: char| c.is_ascii_uppercase())) && indent == 0 {
            return false;
        }
        if open.take().is_some_and(|at| indent > at) {
            nested = true;
        } else if indent > 0 && item.is_none() && !nested {
            return false;
        }
        match key {
            Some((_, "")) => open = Some(indent),
            Some((_, "|" | ">" | "|-" | ">-")) => (block, nested) = (Some(indent), true),
            _ => {}
        }
    }
    nested || lines.first().is_some_and(|first| first.trim() == "---" && lines.iter().skip(1).any(|line| key_of(line).is_some()))
}

/// Words that a sentence has and a command line, outside its quotes, has not.
const PROSE: [&str; 18] =
    ["the", "a", "an", "is", "are", "was", "to", "of", "and", "your", "this", "that", "with", "you", "it", "be", "should", "will"];

/// Programs that are run with words after them: the line is a command only with the sign of an argument.
const PROGRAMS: [&str; 47] = [
    "apt",
    "apt-get",
    "awk",
    "bash",
    "brew",
    "bun",
    "cargo",
    "cat",
    "cd",
    "chmod",
    "chown",
    "cp",
    "curl",
    "deno",
    "docker",
    "echo",
    "export",
    "find",
    "git",
    "go",
    "grep",
    "helm",
    "journalctl",
    "kubectl",
    "ls",
    "make",
    "mkdir",
    "mv",
    "node",
    "npm",
    "npx",
    "pip",
    "pip3",
    "pnpm",
    "python",
    "python3",
    "rm",
    "rsync",
    "scp",
    "sed",
    "source",
    "ssh",
    "systemctl",
    "tar",
    "wget",
    "yarn",
    "touch",
];

/// The words each of these takes first.
fn subcommands(program: &str) -> &'static [&'static str] {
    match program {
        "git" => &[
            "add", "branch", "checkout", "clone", "commit", "diff", "fetch", "init", "log", "merge", "pull", "push", "rebase", "remote",
            "reset", "show", "stash", "status", "switch", "tag", "worktree",
        ],
        "cargo" => &["add", "bench", "build", "check", "clippy", "doc", "fmt", "install", "new", "nextest", "run", "test", "update"],
        "go" => &["build", "fmt", "generate", "get", "install", "mod", "run", "test", "tool", "vet"],
        "npm" | "pnpm" | "yarn" | "bun" => &["add", "build", "ci", "dev", "exec", "i", "init", "install", "run", "start", "test"],
        "docker" => &["build", "compose", "exec", "images", "logs", "ps", "pull", "push", "rm", "run", "stop"],
        "kubectl" => &["apply", "delete", "describe", "exec", "get", "logs"],
        "brew" | "apt" | "apt-get" | "pip" | "pip3" => &["install", "remove", "uninstall", "update", "upgrade"],
        "systemctl" => &["disable", "enable", "restart", "start", "status", "stop"],
        "make" => &["all", "build", "check", "clean", "dev", "fmt", "install", "lint", "run", "test"],
        "helm" => &["install", "list", "repo", "template", "uninstall", "upgrade"],
        "deno" => &["fmt", "lint", "run", "task", "test"],
        _ => &[],
    }
}

/// The line without what stands in quotes; `None` when a quote is left open.
fn unquoted(line: &str) -> Option<String> {
    let (mut out, mut quote) = (String::new(), None);
    for c in line.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'') => {
                quote = Some(c);
                out.push('"');
            }
            None if c == '#' && out.ends_with(' ') => break,
            None => out.push(c),
        }
    }
    quote.is_none().then_some(out)
}

/// An argument no sentence has: a flag, a variable, a quoted text, a path, or a file by its ending. `3.12` is none.
fn file_like(arg: &str) -> bool {
    arg.starts_with(['-', '+', '$', '~', '"', '.', '/'])
        || arg.contains(['/', '*'])
        || arg.contains('=') && arg.len() > 1
        || arg.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && ext.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// Programs whose first argument may be a plain word: a pattern, a mode, a file with no ending.
const FREE_FIRST: [&str; 11] = ["awk", "chmod", "chown", "cp", "grep", "mv", "rsync", "scp", "sed", "ssh", "tar"];

/// Words that say how something went.
const OUTCOME: [&str; 8] = ["again", "error", "failed", "fails", "not", "ok", "passed", "required"];

fn command(line: &str) -> bool {
    let Some(bare) = unquoted(line.trim()) else { return false };
    let mut words: Vec<&str> = bare.split_whitespace().collect();
    // What goes before a program.
    while words.first().is_some_and(|w| *w == "sudo" || assignment(w)) {
        let assigned = words.remove(0);
        if words.is_empty() {
            return assignment(assigned);
        }
    }
    // Columns: a table of commands and what they do.
    if bare.trim_end().contains("   ") {
        return false;
    }
    let Some((&program, args)) = words.split_first() else { return false };
    let script = program.strip_prefix("./").is_some_and(|name| !name.is_empty() && !name.ends_with('/'));
    if args.is_empty() {
        return matches!(program, "ls" | "pwd") || script && program.ends_with(".sh");
    }
    // An assignment of some language, a call, or a word of one that is not English.
    let code = args.first().is_some_and(|a| ["=", ":=", "+=", "->", "=>"].contains(a))
        || args.iter().any(|a| a.match_indices('(').any(|(at, _)| !a[..at].ends_with(['$', '\\'])));
    let foreign = args.iter().any(|a| !a.is_ascii() && !file_like(a));
    if code || foreign || args.iter().any(|a| OUTCOME.contains(&a.to_ascii_lowercase().as_str())) {
        return false;
    }
    let sentence = args.iter().any(|arg| PROSE.contains(&arg.to_ascii_lowercase().as_str()))
        || args.last().is_some_and(|last| last.len() > 1 && *last != ".." && last.ends_with(['.', ':', '?', '!', ',']));
    if sentence || !(script || PROGRAMS.contains(&program)) {
        return false;
    }
    let lone = args.len() == 1 && matches!(program, "cd" | "mkdir");
    let first = args.first().copied().unwrap_or_default();
    let shown = if program == "export" {
        first.contains('=') || first.starts_with('-')
    } else if FREE_FIRST.contains(&program) {
        args.iter().any(|a| file_like(a))
    } else {
        file_like(first)
    };
    script || lone || shown || subcommands(program).contains(&first)
}

fn assignment(word: &str) -> bool {
    word.split_once('=')
        .is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
}

/// Every line a command, a comment or what continues one; or every line a `$ ` prompt's.
fn shell(code: &str) -> bool {
    let (mut commands, mut continued) = (0, false);
    let prompted = filled(code).all(|line| line.starts_with("$ "));
    for line in filled(code).map(str::trim) {
        let continues = line.ends_with('\\');
        if std::mem::replace(&mut continued, continues) || line.starts_with('#') {
            continue;
        }
        let line = if prompted { line.trim_start_matches("$ ") } else { line };
        if !command(line.trim_end_matches('\\')) {
            return false;
        }
        commands += 1;
    }
    commands > 0
}

#[cfg(test)]
#[path = "guess_tests.rs"]
mod tests;
