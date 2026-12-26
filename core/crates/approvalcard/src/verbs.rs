//! What a program does with its words: the high impacts the rules know, and the programs that run
//! other commands.

use crate::reading::{line, program};
use crate::risk::Level;
use crate::runners::{as_shell, awk, code_flags, find, given, in_container, interpreter, run_by, shell, SHELLS};
use crate::words::{Command, Word};

/// Variables that change which program runs, or what a program runs: the same for `X=1 cmd`,
/// `export` and `env`.
pub(crate) fn chooses_programs(name: &str) -> bool {
    let name = name.trim_end_matches('+');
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

pub(crate) const CHANGES: [&str; 12] = ["rm", "mv", "cp", "rmdir", "unlink", "shred", "truncate", "tee", "chmod", "chown", "chgrp", "ln"];

pub(crate) fn any(args: &[Word], wanted: &[&str]) -> bool {
    args.iter().any(|arg| wanted.contains(&arg.text.as_str()))
}

fn high_if(high: bool) -> Level {
    if high {
        Level::High
    } else {
        Level::Unknown
    }
}

pub(crate) fn medium_if(medium: bool) -> Level {
    if medium {
        Level::Medium
    } else {
        Level::Unknown
    }
}

/// Outside whatever the workspace is: an absolute path, a home, a parent or a `.git`.
fn outside(path: &str) -> bool {
    let sink = matches!(path, "/dev/null" | "/dev/stdout" | "/dev/stderr");
    !sink
        && (path.starts_with('/') || path.starts_with('~') || path.split('/').any(|part| part == ".." || part.eq_ignore_ascii_case(".git")))
}

pub(crate) fn written(target: &Word) -> Level {
    high_if(outside(&target.text))
}

/// The words that are not options.
pub(crate) fn operands(args: &[Word]) -> Vec<&Word> {
    args.iter().filter(|arg| !arg.text.starts_with('-') && !arg.text.is_empty()).collect()
}

/// The directories named by `-t` or `--target-directory`.
fn target_directories(args: &[Word]) -> impl Iterator<Item = &str> {
    args.iter().enumerate().filter_map(|(at, arg)| {
        let text = arg.text.as_str();
        let next = || args.get(at + 1).map(|word| word.text.as_str());
        if let Some(long) = text.strip_prefix("--t") {
            long.split_once('=').map(|(_, dir)| dir).or_else(next)
        } else {
            let (_, dir) = text.strip_prefix('-').filter(|_| !text.starts_with("--"))?.split_once('t')?;
            Some(dir).filter(|dir| !dir.is_empty()).or_else(next)
        }
    })
}

/// A `sed` that rewrites a file outside: the script is its first operand unless an option gives it.
fn rewrites(args: &[Word]) -> Level {
    let option = |a: &&Word| a.text.starts_with("-i") || a.text.starts_with("--in-place");
    let given = args.iter().any(|a| matches!(a.text.as_str(), "-e" | "-f") || a.text.starts_with("--expression"));
    let files = operands(args).into_iter().skip(usize::from(!given));
    high_if(args.iter().any(|a| option(&a)) && files.into_iter().any(|file| outside(&file.text)))
}

fn removes(name: &str, args: &[Word]) -> Level {
    let paths = operands(args);
    // A pattern such as `.*` can name the parent directory.
    let hidden = |path: &&Word| path.glob && path.text.split('/').any(|part| part.starts_with('.'));
    if paths.iter().any(hidden) || (matches!(name, "cp" | "mv" | "ln" | "install") && target_directories(args).any(outside)) {
        return Level::High;
    }
    let some_outside = |paths: &[&Word]| paths.iter().any(|path| outside(&path.text));
    let recursive = args.iter().any(|arg| {
        let text = arg.text.as_str();
        text == "--recursive" || (text.starts_with('-') && !text.starts_with("--") && text.contains(['r', 'R']))
    });
    high_if(match name {
        "rm" => (recursive && paths.iter().any(|path| path.dynamic)) || some_outside(&paths),
        "cp" => paths.len() >= 2 && paths.last().is_some_and(|last| outside(&last.text)),
        "tee" => some_outside(&paths),
        "dd" => args.iter().filter_map(|a| a.text.strip_prefix("of=")).any(outside),
        _ => some_outside(&paths),
    })
}

/// What `git rebase --exec` runs.
fn rebase(rest: &[Word], depth: usize) -> Level {
    let commands = rest.iter().enumerate().filter_map(|(at, word)| {
        let text = word.text.as_str();
        if text == "-x" || text == "--exec" {
            return rest.get(at + 1).map(|command| given(command, depth));
        }
        let attached = text.strip_prefix("--exec=").or_else(|| text.strip_prefix("-x"))?;
        Some(given(&Word { text: attached.to_string(), ..word.clone() }, depth))
    });
    commands.max().unwrap_or(Level::Unknown)
}

/// The subcommand of git, after its global options, and whether one of those names a command.
fn git(args: &[Word], simple: &Command, depth: usize) -> Level {
    let mut level = Level::Unknown;
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        let text = arg.text.as_str();
        if matches!(text, "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--exec-path" | "--config-env") {
            at += 2;
        } else if text == "-c" {
            let key = args.get(at + 1).map_or(String::new(), |word| word.text.to_ascii_lowercase());
            let runs = ["alias.", "core.sshcommand", "core.pager", "core.editor", "core.hookspath", "core.fsmonitor"];
            let program = ["sequence.editor", "credential.helper", "gpg.program", "diff.external"];
            level = level.max(medium_if(runs.iter().chain(&program).any(|wanted| key.starts_with(wanted))));
            at += 2;
        } else if text.starts_with('-') {
            at += 1;
        } else {
            break;
        }
    }
    let Some(sub) = args.get(at) else { return level };
    let rest = &args[at + 1..];
    level = level.max(medium_if(sub.dynamic));
    match sub.text.as_str() {
        "push" | "send-pack" => Level::High,
        "subtree" | "lfs" => level.max(high_if(any(rest, &["push"]))),
        "svn" => level.max(high_if(any(rest, &["dcommit"]))),
        "rebase" => level.max(rebase(rest, depth)),
        "bisect" if rest.first().is_some_and(|w| w.text == "run") => level.max(program(&rest[1..], simple, depth + 1)),
        "submodule" => {
            let after = rest.iter().position(|w| w.text == "foreach").map(|at| &rest[at + 1..]).unwrap_or_default();
            let options = after.iter().take_while(|w| w.text.starts_with('-')).count();
            level.max(as_shell(&after[options..], simple, depth))
        }
        // An alias that starts with `!` is a shell command.
        "config" => rest.iter().filter_map(|w| w.text.strip_prefix('!')).map(|c| line(c, depth + 1)).fold(level, Level::max),
        _ => level,
    }
}

/// The programs that publish, deploy or merge.
fn remote(name: &str, args: &[Word], simple: &Command, depth: usize) -> Level {
    // As the strict rules: a pattern among the words may turn into any of them.
    if args.iter().any(|a| a.glob) {
        return Level::High;
    }
    if name == "git" {
        return git(args, simple, depth);
    }
    let paths = operands(args);
    let has = |words: &[&str]| paths.iter().any(|path| words.contains(&path.text.as_str()));
    let high = match name {
        "gh" => paths.windows(2).any(|pair| pair[0].text == "pr" && pair[1].text == "merge"),
        // These take any unambiguous start of the name.
        "npm" | "pnpm" | "yarn" => paths.iter().any(|path| path.text.len() >= 2 && "publish".starts_with(&path.text)),
        "docker" | "podman" => {
            // `buildx` pushes through its output.
            let exports = |a: &Word| {
                let a = a.text.to_ascii_lowercase();
                a.starts_with("--push") || a.contains("type=registry") || a.contains("push=true") || a.contains("push=1")
            };
            has(&["push"]) || args.iter().any(exports)
        }
        "kubectl" => has(&["apply", "delete", "create", "patch", "replace"]),
        "terraform" => has(&["apply", "destroy"]),
        _ => has(&["upgrade", "install", "uninstall", "delete"]),
    };
    // A variable in the place of the subcommand chooses what runs. After an option it may be that
    // option's value.
    let chosen = args.iter().enumerate().find(|(_, a)| !a.text.starts_with('-'));
    let chosen = chosen.is_some_and(|(at, a)| a.dynamic && (at == 0 || !args[at - 1].text.starts_with('-')));
    let inside = match name {
        "docker" | "podman" | "kubectl" => in_container(args, simple, depth),
        // The script a package manager is told to run.
        "npm" | "pnpm" | "yarn" => {
            let run = paths.iter().position(|a| matches!(a.text.as_str(), "run" | "run-script" | "exec" | "dlx" | "x"));
            medium_if(run.and_then(|at| paths.get(at + 1)).is_some_and(|script| script.dynamic))
        }
        _ => Level::Unknown,
    };
    high_if(high).max(medium_if(chosen)).max(inside)
}

/// Whether the command changes the directory to one that may be outside the workspace.
pub(crate) fn leaves(simple: &Command) -> bool {
    let Some((first, args)) = simple.words.split_first() else { return false };
    match first.text.as_str() {
        "popd" => true,
        "cd" | "chdir" | "pushd" => {
            args.iter().any(|a| a.text == "-" || a.glob) || operands(args).first().is_none_or(|to| !to.dynamic && outside(&to.text))
        }
        _ => false,
    }
}

/// Whether the command writes or removes files.
pub(crate) fn changes(simple: &Command) -> bool {
    !simple.writes.is_empty()
        || simple.words.first().is_some_and(|first| {
            let name = first.text.rsplit('/').next().unwrap_or_default();
            CHANGES.contains(&name) || matches!(name, "dd" | "install")
        })
}

/// What the program `name` does with `args`.
pub(crate) fn of(name: &str, args: &[Word], simple: &Command, depth: usize) -> Level {
    if let Some(level) = run_by(name, args, simple, depth) {
        return level;
    }
    match name {
        "git" | "gh" | "npm" | "pnpm" | "yarn" | "docker" | "podman" | "kubectl" | "terraform" | "helm" => {
            remote(name, args, simple, depth)
        }
        "sed" | "gsed" => rewrites(args),
        "rm" | "mv" | "cp" | "rmdir" | "unlink" | "shred" | "truncate" | "tee" | "dd" | "chmod" | "chown" | "chgrp" | "ln" | "install" => {
            removes(name, args)
        }
        "find" => find(args, simple, depth),
        "eval" => {
            let joined: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
            Level::Medium.max(line(&joined.join(" "), depth + 1))
        }
        "source" | "." => medium_if(args.first().is_some_and(|a| a.dynamic)),
        "trap" => args.first().map_or(Level::Unknown, |a| medium_if(a.dynamic).max(line(&a.text, depth + 1))),
        "alias" => args.iter().filter_map(|a| a.text.split_once('=')).map(|(_, c)| line(c, depth + 1)).max().unwrap_or(Level::Unknown),
        "export" | "declare" | "typeset" | "local" | "readonly" => {
            args.iter().map(|a| medium_if(a.text.split('=').next().is_some_and(chooses_programs))).max().unwrap_or(Level::Unknown)
        }
        "go" => medium_if(args.iter().any(|a| {
            let option = a.text.trim_start_matches('-').split('=').next().unwrap_or_default();
            a.text.starts_with('-') && matches!(option, "exec" | "toolexec" | "vettool")
        })),
        _ if name.ends_with("awk") => awk(args),
        _ if SHELLS.contains(&name) => shell(args, simple, depth),
        _ if !code_flags(name).is_empty() => interpreter(name, args, simple, depth),
        _ => Level::Unknown,
    }
}
