//! The default risk rules and the workspace's lists. Where a Go rule reads a command one way and a
//! stricter reading exists, a command matches if either does.

use crate::lex::{self, Refused};
use crate::paths::{enters_git, is_outside};
use crate::words::{self, Parsed};
use crate::{git, programs, scripts, Command, Options, Risk, Rule, Verdict};

fn read(command: &str) -> Result<Vec<Parsed>, Refused> {
    lex::lex(command)?.into_iter().map(words::parse).collect()
}

/// The simple commands of a command line, or `None` when it cannot be read.
pub fn split(command: &str) -> Option<Vec<Command>> {
    if is_blank(command) {
        return Some(Vec::new());
    }
    Some(read(command).ok()?.into_iter().map(|parsed| parsed.command).collect())
}

fn is_blank(command: &str) -> bool {
    command.chars().all(|c| matches!(c, ' ' | '\t' | '\n'))
}

fn verdict(risk: Risk, rule: Rule, parsed: Vec<Parsed>) -> Verdict {
    Verdict { ask: true, risk, rule: Some(rule), commands: parsed.into_iter().map(|p| p.command).collect() }
}

fn unparsable() -> Verdict {
    Verdict { ask: true, risk: Risk::External, rule: Some(Rule::Unparsable), commands: Vec::new() }
}

/// Judges a command line.
pub fn inspect(command: &str, options: &Options<'_>) -> Verdict {
    inspect_parsed(command, options).0
}

/// The verdict and, when nothing asks, the parsed commands.
fn inspect_parsed(command: &str, options: &Options<'_>) -> (Verdict, Vec<Parsed>) {
    let quiet =
        |risk, parsed: &[Parsed]| Verdict { ask: false, risk, rule: None, commands: parsed.iter().map(|p| p.command.clone()).collect() };
    if is_blank(command) {
        return (quiet(Risk::Read, &[]), Vec::new());
    }
    let Ok(parsed) = read(command) else {
        return (unparsable(), Vec::new());
    };
    if parsed.is_empty() {
        return (quiet(Risk::Read, &[]), Vec::new());
    }
    if downloads_into_code(&parsed) {
        return (verdict(Risk::External, Rule::DownloadPipe, parsed), Vec::new());
    }
    // What a pipe or a file feeds to a shell is not in the command line.
    let fed = |i: usize| i > 0 && parsed[i - 1].command.piped_to;
    if parsed.iter().enumerate().any(|(i, p)| p.reads_input && (p.input_redirect || fed(i))) {
        return (unparsable(), Vec::new());
    }
    let moved = moves_away(&parsed, options.roots);
    let matched = parsed.iter().find_map(|p| default_rule(p, options.roots, moved));
    if let Some((risk, rule)) = matched {
        return (verdict(risk, rule, parsed), Vec::new());
    }
    if requires_confirmation(options) {
        return (verdict(Risk::External, Rule::EnvTag, parsed), Vec::new());
    }
    if parsed.iter().any(|p| matches_ask(p, options.shell_ask)) {
        return (verdict(Risk::Write, Rule::WorkspaceAsk, parsed), Vec::new());
    }
    if parsed.iter().any(|p| p.privileged) {
        return (verdict(Risk::External, Rule::Privilege, parsed), Vec::new());
    }
    if parsed.iter().any(|p| p.assigns) {
        return (verdict(Risk::Write, Rule::EnvAssignment, parsed), Vec::new());
    }
    (quiet(Risk::Write, &parsed), parsed)
}

/// Whether `shell_allow` covers every command of the line and nothing else asks.
pub fn is_allowed(command: &str, options: &Options<'_>) -> bool {
    let (verdict, parsed) = inspect_parsed(command, options);
    !verdict.ask
        && !parsed.is_empty()
        && parsed.iter().all(|p| !p.wrapped && !p.unclear && !p.assigns && options.shell_allow.iter().any(|prefix| allows(p, prefix)))
}

fn requires_confirmation(options: &Options<'_>) -> bool {
    !options.target.is_empty() && options.tags.is_none_or(|tags| tags.requires_confirmation(options.env_tag))
}

/// Go's match: the text as written, or the name and arguments joined, starts with the entry.
fn text_prefix(command: &Command, prefix: &str) -> bool {
    let prefix = prefix.trim();
    if prefix.is_empty() {
        return false;
    }
    let joined = format!("{} {}", command.name, command.args.join(" "));
    [command.raw.trim(), joined.trim()]
        .iter()
        .any(|text| text.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')))
}

/// The words of a list entry, when it is one simple command of literal words.
fn entry_words(prefix: &str) -> Option<Vec<String>> {
    let mut segments = lex::lex(prefix.trim()).ok()?;
    let segment = segments.pop()?;
    let literal = segments.is_empty()
        && segment.redirects.is_empty()
        && !segment.input_redirect
        && !segment.piped_to
        && segment.words.iter().all(|w| !w.altered);
    literal.then(|| segment.words.into_iter().map(|w| w.text).collect())
}

/// Whether the command's words start with `words`, comparing `first` as the program.
fn starts_with(command: &Command, first: &str, words: &[String]) -> bool {
    words.split_first().is_some_and(|(program, rest)| {
        program == first && rest.len() <= command.args.len() && rest.iter().zip(&command.args).all(|(a, b)| a == b)
    })
}

/// An ask entry matches as widely as either reading lets it.
fn matches_ask(parsed: &Parsed, entries: &[String]) -> bool {
    let command = &parsed.command;
    entries.iter().any(|entry| {
        text_prefix(command, entry)
            || entry_words(entry).is_some_and(|words| {
                starts_with(command, &command.name, &words) || starts_with(command, &command.base.to_ascii_lowercase(), &words)
            })
    })
}

/// An allow entry matches only when both readings do: a quoted argument with a blank in it is one
/// word, not two.
fn allows(parsed: &Parsed, entry: &str) -> bool {
    let command = &parsed.command;
    text_prefix(command, entry) && entry_words(entry).is_some_and(|words| starts_with(command, &command.name, &words))
}

fn downloads_into_code(parsed: &[Parsed]) -> bool {
    let mut downloading = false;
    for p in parsed {
        let base = p.command.base.to_ascii_lowercase();
        if downloading && programs::runs_code(&base) {
            return true;
        }
        downloading = p.command.piped_to && (downloading || base == "curl" || base == "wget");
    }
    false
}

/// Whether some command changes the directory to one that may be outside the roots.
fn moves_away(parsed: &[Parsed], roots: &[String]) -> bool {
    parsed.iter().any(|p| {
        let target = non_flags(&p.command.args);
        match p.command.base.as_str() {
            "popd" => true,
            // Inside `.git` a relative write is as far from the workspace's files as outside it.
            "cd" | "chdir" | "pushd" => {
                p.glob_args || p.command.args.iter().any(|a| a == "-") || target.first().is_none_or(|t| leaves(t, roots))
            }
            _ => false,
        }
    })
}

fn default_rule(parsed: &Parsed, roots: &[String], moved: bool) -> Option<(Risk, Rule)> {
    let command = &parsed.command;
    let base = command.base.to_ascii_lowercase();
    if pushes_remote(&base, &command.args, parsed.glob_args) {
        return Some((Risk::External, Rule::RemotePush));
    }
    if deploys(&base, &command.args, parsed.glob_args) {
        return Some((Risk::External, Rule::DeployInfra));
    }
    let changes = changes_files(&base) || rewrites(&base, &command.args);
    let writes = !command.redirects.is_empty() || changes;
    let destructive = destroys_outside(&base, &command.args, roots)
        || redirects_outside(command, roots)
        || (moved && writes)
        // A pattern such as `.*` can name the parent directory.
        || (parsed.glob_args && changes && command.args.iter().any(|a| a.split('/').any(|part| part.starts_with('.') && part.contains(['*', '?', '[']))));
    destructive.then_some((Risk::Destructive, Rule::DestructiveOutside))
}

fn non_flags(args: &[String]) -> Vec<&str> {
    let mut operands_only = false;
    let mut out = Vec::new();
    for arg in args {
        if arg == "--" {
            operands_only = true;
        } else if (operands_only || !arg.starts_with('-')) && !arg.is_empty() {
            // An empty operand is skipped: the Go host drops one written before a redirection.
            out.push(arg.as_str());
        }
    }
    out
}

/// The global options of git that take a value, as the Go host knows them.
const GIT_VALUED_GO: &[&str] = &["-C", "-c", "--git-dir", "--work-tree", "--namespace"];

/// The subcommand of git, after its global options.
fn git_subcommand<'a>(args: &'a [String], valued: &[&str]) -> Option<&'a str> {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if arg == "--" {
            return non_flags(&args[i + 1..]).first().copied();
        }
        if valued.contains(&arg.as_str()) {
            i += 2;
        } else if arg.starts_with('-') || arg.is_empty() {
            i += 1;
        } else {
            return Some(arg);
        }
    }
    None
}

fn pushes_remote(base: &str, args: &[String], glob: bool) -> bool {
    let operands = non_flags(args);
    let has = |word: &str| operands.contains(&word);
    match base {
        "git" => {
            let sub = git_subcommand(args, git::VALUED);
            glob || git_subcommand(args, GIT_VALUED_GO) == Some("push")
                || matches!(sub, Some("push" | "send-pack"))
                || (matches!(sub, Some("subtree" | "lfs")) && has("push"))
                || (sub == Some("svn") && has("dcommit"))
        }
        "gh" => glob || operands.windows(2).any(|pair| pair == ["pr", "merge"]),
        // These take any unambiguous start of the name.
        "npm" | "pnpm" | "yarn" => glob || operands.iter().any(|word| word.len() >= 2 && "publish".starts_with(word)),
        "docker" | "podman" => {
            // `buildx` pushes through its output, also set with `--set`.
            let exports = |a: &String| {
                let a = a.to_ascii_lowercase();
                a.contains("type=registry") || a.contains("push=true") || a.contains("push=1")
            };
            glob || has("push") || args.iter().any(|a| a == "--push" || a.starts_with("--push=") || exports(a))
        }
        _ => false,
    }
}

fn deploys(base: &str, args: &[String], glob: bool) -> bool {
    let verbs: &[&str] = match base {
        "kubectl" => &["apply", "delete", "create", "patch", "replace"],
        "terraform" => &["apply", "destroy"],
        "helm" => &["upgrade", "install", "uninstall", "delete"],
        _ => return false,
    };
    glob || non_flags(args).iter().any(|operand| verbs.contains(operand))
}

fn changes_files(base: &str) -> bool {
    matches!(
        base,
        "rm" | "mv" | "cp" | "rmdir" | "unlink" | "shred" | "truncate" | "tee" | "dd" | "chmod" | "chown" | "chgrp" | "ln" | "install"
    )
}

/// The files a `sed -i` rewrites; `None` for any other command.
fn rewritten<'a>(base: &str, args: &'a [String]) -> Option<Vec<&'a str>> {
    if !matches!(base, "sed" | "gsed") {
        return None;
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Some(scripts::sed_line(&args)).filter(|sed| sed.in_place).map(|sed| sed.files)
}

fn rewrites(base: &str, args: &[String]) -> bool {
    rewritten(base, args).is_some()
}

fn leaves(path: &str, roots: &[String]) -> bool {
    is_outside(path, roots) || enters_git(path)
}

/// The destination directories `cp`, `mv`, `install` and `ln` take in an option: a group of short
/// flags holding `t`, or any start of `--target-directory`. The value is attached or the next word.
fn target_directories(args: &[String]) -> Vec<&str> {
    let mut targets = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        if arg == "--" {
            break;
        }
        let attached = if arg.starts_with("--") {
            programs::long_option(arg, "--target-directory", 3).then(|| arg.split_once('=').map(|(_, dir)| dir))
        } else if arg.starts_with('-') {
            arg.split_once('t').map(|(_, dir)| Some(dir).filter(|dir| !dir.is_empty()))
        } else {
            None
        };
        if let Some(value) = attached {
            targets.extend(value.or_else(|| args.get(i + 1).map(String::as_str)));
        }
    }
    targets
}

fn destroys_outside(base: &str, args: &[String], roots: &[String]) -> bool {
    let operands = non_flags(args);
    let outside = |paths: &[&str]| paths.iter().any(|p| leaves(p, roots));
    match base {
        "rm" => {
            let recursive =
                args.iter().any(|a| a == "--recursive" || (a.starts_with('-') && !a.starts_with("--") && a.contains(['r', 'R'])));
            (recursive && operands.iter().any(|a| a.contains('$'))) || outside(&operands)
        }
        "mv" | "cp" => {
            let mut targets = target_directories(args);
            if operands.len() >= 2 {
                targets.extend(operands.last());
            }
            // A move also removes its sources.
            outside(&targets) || (base == "mv" && outside(&operands))
        }
        "ln" | "install" => outside(&target_directories(args)) || outside(&operands),
        "dd" => args.iter().filter_map(|a| a.strip_prefix("of=")).any(|p| leaves(p, roots) && !is_sink(p)),
        "tee" => operands.iter().any(|p| leaves(p, roots) && !is_sink(p)),
        "rmdir" | "unlink" | "shred" | "truncate" | "chmod" | "chown" | "chgrp" => outside(&operands),
        _ => rewritten(base, args).is_some_and(|files| outside(&files)),
    }
}

fn is_sink(path: &str) -> bool {
    matches!(path, "/dev/null" | "/dev/stdout" | "/dev/stderr")
}

fn redirects_outside(command: &Command, roots: &[String]) -> bool {
    command.redirects.iter().any(|target| !is_sink(target) && leaves(target, roots))
}
