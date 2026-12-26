//! What a program does with its words: the high impacts the rules know, and the programs that run
//! other commands.

use crate::reading::{line, program};
use crate::risk::Level;
use crate::words::{Command, Word};

fn any(args: &[Word], wanted: &[&str]) -> bool {
    args.iter().any(|arg| wanted.contains(&arg.text.as_str()))
}

fn high_if(high: bool) -> Level {
    if high {
        Level::High
    } else {
        Level::Unknown
    }
}

fn medium_if(medium: bool) -> Level {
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
fn operands(args: &[Word]) -> Vec<&Word> {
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

/// The subcommand of git, after its global options, and whether one of those names a command.
fn git(args: &[Word], depth: usize) -> Level {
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
        // An alias that starts with `!` is a shell command.
        "config" => rest.iter().filter_map(|w| w.text.strip_prefix('!')).map(|c| line(c, depth + 1)).fold(level, Level::max),
        _ => level,
    }
}

/// The programs that publish, deploy or merge.
fn remote(name: &str, args: &[Word], depth: usize) -> Level {
    // As the strict rules: a pattern among the words may turn into any of them.
    if args.iter().any(|a| a.glob) {
        return Level::High;
    }
    if name == "git" {
        return git(args, depth);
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
    high_if(high).max(medium_if(chosen))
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

/// The options of a wrapper that take the next word.
fn valued(wrapper: &str) -> &'static [&'static str] {
    match wrapper {
        "env" => &["-u", "--unset", "-C", "--chdir"],
        "nice" => &["-n", "--adjustment"],
        "timeout" => &["-s", "-k", "--signal", "--kill-after"],
        "stdbuf" => &["-i", "-o", "-e"],
        "ionice" => &["-c", "-n", "-p", "-P", "-u"],
        "xargs" => &["-I", "-n", "-P", "-L", "-d", "-E", "-s", "-a"],
        "exec" => &["-a"],
        _ => &[],
    }
}

/// The words a wrapper runs: what is left after its options, its assignments and its own
/// operands.
fn wrapped<'a>(name: &str, args: &'a [Word]) -> (&'a [Word], Level) {
    let mut at = 0;
    let mut level = Level::Unknown;
    while let Some(arg) = args.get(at) {
        let text = arg.text.as_str();
        if text.starts_with('-') {
            at += if valued(name).contains(&text) { 2 } else { 1 };
        } else if name == "env" && text.contains('=') {
            let key = text.split('=').next().unwrap_or_default();
            level = level.max(medium_if(key == "PATH" || key.starts_with("LD_") || key.starts_with("GIT_")));
            at += 1;
        } else {
            break;
        }
    }
    // The duration of `timeout`, the directory of `chroot`, the lock of `flock`.
    at += usize::from(matches!(name, "timeout" | "chroot" | "flock" | "chrt"));
    (args.get(at..).unwrap_or_default(), level)
}

/// Programs whose words a command of a vendor passes to another program.
fn run_by(name: &str, args: &[Word], simple: &Command, depth: usize) -> Option<Level> {
    let level = match name {
        "env" | "nice" | "nohup" | "timeout" | "time" | "setsid" | "command" | "exec" | "stdbuf" | "ionice" | "chrt" | "builtin" => {
            let (words, level) = wrapped(name, args);
            let split_string = args.iter().position(|a| a.text == "-S").and_then(|at| args.get(at + 1));
            let split = split_string.map_or(Level::Unknown, |w| line(&w.text, depth + 1));
            level.max(split).max(program(words, simple, depth + 1))
        }
        "sudo" | "doas" | "pkexec" | "su" | "runuser" => Level::High,
        // What they append is read from their input: unknown words.
        "xargs" | "parallel" => {
            let (words, level) = wrapped(name, args);
            let mut words = words.to_vec();
            words.push(Word { text: "$input".to_string(), dynamic: true, glob: false });
            level.max(asked(&words, simple, depth))
        }
        "flock" | "strace" | "ltrace" | "chroot" | "nsenter" | "unshare" | "busybox" | "toybox" | "systemd-run" | "taskset" | "setpriv"
        | "prlimit" | "choom" | "runcon" => {
            let (words, level) = wrapped(name, args);
            Level::Medium.max(level).max(program(words, simple, depth + 1))
        }
        "watch" => {
            let (words, level) = wrapped(name, args);
            let joined: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
            level.max(line(&joined.join(" "), depth + 1))
        }
        _ => return None,
    };
    Some(level)
}

/// A command run on what a program finds or reads: medium when the rules would ask about it.
fn asked(words: &[Word], simple: &Command, depth: usize) -> Level {
    let inner = program(words, simple, depth + 1);
    let changes = words.first().is_some_and(|first| {
        let name = first.text.rsplit('/').next().unwrap_or_default();
        CHANGES.contains(&name) || SHELLS.contains(&name) || matches!(name, "git" | "kubectl" | "docker" | "terraform" | "helm")
    });
    inner.max(medium_if(changes))
}

const CHANGES: [&str; 12] = ["rm", "mv", "cp", "rmdir", "unlink", "shred", "truncate", "tee", "chmod", "chown", "chgrp", "ln"];

const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "dash", "ksh", "ash", "fish", "csh"];

fn find(args: &[Word], simple: &Command, depth: usize) -> Level {
    let mut level = medium_if(any(args, &["-delete"]));
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if matches!(arg.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
            let words: Vec<Word> = rest
                .by_ref()
                .take_while(|w| !matches!(w.text.as_str(), ";" | "+"))
                .map(|w| Word { dynamic: w.dynamic || w.text.contains("{}"), ..w.clone() })
                .collect();
            level = level.max(asked(&words, simple, depth));
        }
    }
    level
}

/// A shell: what `-c`, a here-document or a pipe gives it to run.
fn shell(args: &[Word], simple: &Command, depth: usize) -> Level {
    let inline = args.iter().position(|a| a.text.starts_with('-') && !a.text.starts_with("--") && a.text.contains('c'));
    if let Some(at) = inline {
        let code = args.get(at + 1..).and_then(|rest| rest.iter().find(|a| !a.text.starts_with('-')));
        return code.map_or(Level::Medium, |code| medium_if(code.dynamic).max(line(&code.text, depth + 1)));
    }
    let fed = simple.fed.iter().map(|body| medium_if(body.dynamic).max(line(&body.text, depth + 1))).max();
    let script = operands(args).first().map(|script| medium_if(script.dynamic));
    fed.or(script).unwrap_or_else(|| medium_if(simple.piped))
}

/// The option after which an interpreter takes code.
fn code_flags(name: &str) -> &'static [&'static str] {
    if name.starts_with("python") {
        &["-c"]
    } else if name.starts_with("node") || name == "bun" {
        &["-e", "-p", "--eval", "--print"]
    } else if name.starts_with("perl") {
        &["-e", "-E"]
    } else if name.starts_with("ruby") || name.starts_with("lua") {
        &["-e"]
    } else if name.starts_with("php") {
        &["-r"]
    } else if name == "deno" {
        &["eval"]
    } else {
        &[]
    }
}

/// Code of another language: medium when it starts programs, high when a string in it is a high
/// command.
fn code(text: &str, depth: usize) -> Level {
    let starts = ["system(", "subprocess", "child_process", "popen", "exec(", "execsync", "spawn(", "os.exec", "`"];
    let lowered = text.to_ascii_lowercase();
    let mut level = medium_if(starts.iter().any(|word| lowered.contains(word)));
    if level > Level::Unknown {
        let strings = text.split(['\'', '"']).skip(1).step_by(2);
        level = strings.map(|string| line(string, depth + 1)).filter(|found| *found == Level::High).fold(level, Level::max);
    }
    level
}

fn interpreter(name: &str, args: &[Word], simple: &Command, depth: usize) -> Level {
    let flags = code_flags(name);
    let inline = args.iter().enumerate().filter_map(|(at, arg)| {
        let next = || args.get(at + 1).map_or(Level::Medium, |text| medium_if(text.dynamic).max(code(&text.text, depth)));
        if flags.contains(&arg.text.as_str()) {
            return Some(next());
        }
        // `-ne 'code'` and `-c'code'`.
        let letters = arg.text.strip_prefix('-').filter(|letters| !letters.starts_with('-'))?;
        let (at, flag) = flags
            .iter()
            .filter_map(|flag| flag.strip_prefix('-').filter(|letter| letter.len() == 1))
            .find_map(|letter| letters.find(letter).map(|at| (at, letter)))?;
        let attached = &letters[at + flag.len()..];
        Some(if attached.is_empty() { next() } else { medium_if(arg.dynamic).max(code(attached, depth)) })
    });
    if let Some(level) = inline.max() {
        return level;
    }
    let fed = simple.fed.iter().map(|body| code(&body.text, depth)).max();
    let script = operands(args).first().map(|script| medium_if(script.dynamic));
    fed.or(script).unwrap_or_else(|| medium_if(simple.piped))
}

/// What the program `name` does with `args`.
pub(crate) fn of(name: &str, args: &[Word], simple: &Command, depth: usize) -> Level {
    if let Some(level) = run_by(name, args, simple, depth) {
        return level;
    }
    match name {
        "git" | "gh" | "npm" | "pnpm" | "yarn" | "docker" | "podman" | "kubectl" | "terraform" | "helm" => remote(name, args, depth),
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
        "export" | "declare" | "typeset" | "local" | "readonly" => args
            .iter()
            .map(|a| {
                medium_if(a.text.split('=').next().is_some_and(|key| key == "PATH" || key.starts_with("LD_") || key.starts_with("GIT_")))
            })
            .max()
            .unwrap_or(Level::Unknown),
        "go" => medium_if(args.iter().any(|a| {
            let option = a.text.trim_start_matches('-').split('=').next().unwrap_or_default();
            a.text.starts_with('-') && matches!(option, "exec" | "toolexec" | "vettool")
        })),
        _ if name.ends_with("awk") => medium_if(args.iter().any(|a| a.text.contains("system(") || a.text.contains("| \""))),
        _ if SHELLS.contains(&name) => shell(args, simple, depth),
        _ if !code_flags(name).is_empty() => interpreter(name, args, simple, depth),
        _ => Level::Unknown,
    }
}
