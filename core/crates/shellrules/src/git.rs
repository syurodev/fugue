//! The forms of `git` that run a program named in the command line, or change settings that do.

use crate::programs::long_option;

/// The global options that take a value.
pub(crate) const VALUED: &[&str] =
    &["-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix", "--attr-source"];

/// Where the subcommand is, after the global options.
fn subcommand_at(args: &[String]) -> usize {
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        if VALUED.contains(&arg.as_str()) {
            at += 2;
        } else if arg.starts_with('-') || arg.is_empty() {
            at += 1;
        } else {
            break;
        }
    }
    at.min(args.len())
}

/// Whether a group of short options holds `letter`.
fn short(arg: &str, letter: char) -> bool {
    arg.starts_with('-') && !arg.starts_with("--") && arg.contains(letter)
}

/// `git config` that does more than read. Git takes any unambiguous start of an option, so what
/// reads is listed and every other word starting with `-` is a write.
fn writes_config(args: &[String]) -> bool {
    if args.is_empty() || matches!(args.first().map(String::as_str), Some("get" | "list")) {
        return false;
    }
    let mut read_flag = false;
    let mut operands = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            // The next word is a value, even when it looks like a flag.
            "-f" | "--file" | "--blob" | "--type" | "--default" => {
                rest.next();
            }
            "-l" | "--list" | "--get" | "--get-all" | "--get-regexp" | "--get-urlmatch" | "--get-color" | "--get-colorbool" => {
                read_flag = true;
            }
            "--global" | "--local" | "--system" | "--worktree" | "--show-origin" | "--show-scope" | "--includes" | "--no-includes"
            | "--bool" | "--int" | "--path" | "--name-only" | "-z" | "--null" => {}
            flag if ["--file=", "--blob=", "--type=", "--default="].iter().any(|valued| flag.starts_with(valued)) => {}
            flag if flag.starts_with('-') => return true,
            _ => operands.push(arg),
        }
    }
    // `git config section.key` prints the value.
    !read_flag && !(operands.len() == 1 && operands[0].contains('.'))
}

pub(crate) fn runs_or_configures(args: &[String]) -> bool {
    let at = subcommand_at(args);
    let (globals, rest) = args.split_at(at);
    // Settings given on the command line can name programs for git to run.
    if globals.iter().any(|a| a == "-c" || a.starts_with("--config-env") || a.starts_with("--exec-path=")) {
        return true;
    }
    let Some((sub, rest)) = rest.split_first() else {
        return false;
    };
    let has = |word: &str| rest.iter().any(|a| a == word);
    if rest.iter().any(|a| long_option(a, "--upload-pack", 4) || long_option(a, "--receive-pack", 6) || long_option(a, "--exec", 4)) {
        return true;
    }
    if matches!(sub.as_str(), "clone" | "ls-remote") && rest.iter().any(|a| long_option(a, "--upload-pack", 3)) {
        return true;
    }
    match sub.as_str() {
        "filter-branch" | "filter-repo" => true,
        "submodule" => has("foreach"),
        "bisect" => has("run"),
        "rebase" => rest.iter().any(|a| short(a, 'x')),
        "difftool" => rest.iter().any(|a| short(a, 'x') || long_option(a, "--extcmd", 5)),
        "grep" => rest.iter().any(|a| short(a, 'O') || long_option(a, "--open-files-in-pager", 4)),
        "clone" => rest.iter().any(|a| short(a, 'c') || short(a, 'u') || long_option(a, "--config", 4) || long_option(a, "--template", 4)),
        "init" => rest.iter().any(|a| long_option(a, "--template", 4)),
        "config" => writes_config(rest),
        _ => false,
    }
}
