//! Programs that run other programs or code: wrappers, shells, interpreters, `find`, `xargs`,
//! containers and package runners. A fixed set; a command can run others this does not know.

use crate::reading::{line, program};
use crate::risk::Level;
use crate::verbs::{any, chooses_programs, medium_if, operands, CHANGES};
use crate::words::{Command, Word};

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
        "watch" => &["-n", "--interval", "-q", "--equexit"],
        "container" => {
            &["-e", "--env", "-u", "--user", "-w", "--workdir", "--env-file", "--detach-keys", "-c", "--container", "-n", "--namespace"]
        }
        "uv" => &["--with", "--python", "-p", "--project", "--directory", "--env-file", "--extra", "--group"],
        "npx" => &["-p", "--package"],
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
            level = level.max(medium_if(chooses_programs(key)));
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
pub(crate) fn run_by(name: &str, args: &[Word], simple: &Command, depth: usize) -> Option<Level> {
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
            // What stands where the input is put is unknown too.
            let marker = replaced(args);
            let (words, level) = wrapped(name, args);
            let mut words: Vec<Word> = words.iter().map(|w| Word { dynamic: w.dynamic || w.text.contains(marker), ..w.clone() }).collect();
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
            level.max(as_shell(words, simple, depth))
        }
        "npx" | "bunx" | "pnpx" => {
            let call = args.iter().position(|a| matches!(a.text.as_str(), "-c" | "--call")).and_then(|at| args.get(at + 1));
            let (words, level) = wrapped("npx", args);
            level.max(call.map_or_else(|| program(words, simple, depth + 1), |code| given(code, depth)))
        }
        "uv" => {
            let run = args.iter().position(|a| a.text == "run")?;
            let (words, level) = wrapped(name, &args[run + 1..]);
            level.max(program(words, simple, depth + 1))
        }
        _ => return None,
    };
    Some(level)
}

/// What `xargs` and `parallel` put their input in place of.
fn replaced(args: &[Word]) -> &str {
    let named = args.iter().enumerate().find_map(|(at, arg)| {
        let text = arg.text.as_str();
        if text == "-I" {
            return args.get(at + 1).map(|word| word.text.as_str());
        }
        text.strip_prefix("-I").or_else(|| text.strip_prefix("--replace="))
    });
    named.filter(|marker| !marker.is_empty()).unwrap_or("{}")
}

/// A word that is a command line of its own.
pub(crate) fn given(code: &Word, depth: usize) -> Level {
    medium_if(code.dynamic).max(line(&code.text, depth + 1))
}

/// Words that are joined and read by a shell, as `watch` and `git submodule foreach` do.
pub(crate) fn as_shell(words: &[Word], simple: &Command, depth: usize) -> Level {
    let joined: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    // A quoted first word holds a whole line: it is no program name.
    let named = words.first().is_some_and(|first| !first.text.contains(char::is_whitespace));
    let run = if named { program(words, simple, depth + 1) } else { Level::Unknown };
    run.max(line(&joined.join(" "), depth + 1))
}

/// `docker exec` and `kubectl exec`: the command after the container.
pub(crate) fn in_container(args: &[Word], simple: &Command, depth: usize) -> Level {
    let Some(at) = args.iter().position(|a| a.text == "exec") else { return Level::Unknown };
    let rest = &args[at + 1..];
    let command = match rest.iter().position(|a| a.text == "--") {
        Some(end) => &rest[end + 1..],
        None => wrapped("container", rest).0.get(1..).unwrap_or_default(),
    };
    program(command, simple, depth + 1)
}

/// The program of an `awk`: one the shell computes can run anything.
pub(crate) fn awk(args: &[Word]) -> Level {
    let mut at = 0;
    let mut script = None;
    while let Some(arg) = args.get(at) {
        match arg.text.as_str() {
            "-F" | "-v" => at += 2,
            "-f" | "-e" => {
                script = args.get(at + 1);
                break;
            }
            text if text.len() > 1 && text.starts_with('-') => at += 1,
            _ => {
                script = Some(arg);
                break;
            }
        }
    }
    let spawns = args.iter().any(|a| a.text.contains("system(") || a.text.contains("| \""));
    medium_if(spawns || script.is_some_and(|script| script.dynamic))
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

pub(crate) const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "dash", "ksh", "ash", "fish", "csh"];

pub(crate) fn find(args: &[Word], simple: &Command, depth: usize) -> Level {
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
pub(crate) fn shell(args: &[Word], simple: &Command, depth: usize) -> Level {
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
pub(crate) fn code_flags(name: &str) -> &'static [&'static str] {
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

pub(crate) fn interpreter(name: &str, args: &[Word], simple: &Command, depth: usize) -> Level {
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
    let script = operands(args).first().map(|script| medium_if(script.dynamic));
    // With a script to run, what is fed is its input.
    let computed = |body: &Word| medium_if(body.dynamic && script.is_none());
    let fed = simple.fed.iter().map(|body| computed(body).max(code(&body.text, depth))).max();
    fed.max(script).unwrap_or_else(|| medium_if(simple.piped))
}
