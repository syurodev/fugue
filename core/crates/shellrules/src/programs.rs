//! What known programs do with their arguments: which run text the rules cannot read.

use crate::lex::Word;
use crate::{git, scripts};

/// Programs that run text or commands the rules cannot read.
const OPAQUE: &[&str] = &[
    "eval",
    "source",
    ".",
    "builtin",
    "trap",
    "alias",
    "unalias",
    "enable",
    "mapfile",
    "readarray",
    "fc",
    "bind",
    "complete",
    "xargs",
    "watch",
    "parallel",
    "busybox",
    "toybox",
    "flock",
    "unshare",
    "nsenter",
    "chroot",
    "strace",
    "ltrace",
    "script",
    "su",
    "ssh",
    "systemd-run",
    "runuser",
    "pkexec",
    "at",
    "batch",
    "crontab",
    "expect",
    "tmux",
    "screen",
    "bwrap",
    "firejail",
    "osascript",
    "taskset",
    "setarch",
    "prlimit",
    "linux32",
    "linux64",
    "setpriv",
    "choom",
    "runcon",
    "dbus-run-session",
    "ssh-agent",
    "sg",
    "unbuffer",
    "coreutils",
    "emulate",
    "filter-branch",
    "let",
];

const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish", "ash", "csh", "tcsh", "rbash", "rzsh", "static-sh", "mksh", "tclsh"];

/// Whether `args` hold the flag, also inside a group of short flags.
fn has_flag(args: &[String], flag: &str) -> bool {
    let short = flag.strip_prefix('-').filter(|letter| !letter.starts_with('-'));
    args.iter().any(|arg| {
        arg == flag
            || arg.strip_prefix(flag).is_some_and(|rest| rest.starts_with('='))
            || short.is_some_and(|letter| arg.starts_with('-') && !arg.starts_with("--") && arg.contains(letter))
    })
}

/// Whether `arg` is a long option that is `full` or an abbreviation of it at least `min` long,
/// with or without `=value`.
pub(crate) fn long_option(arg: &str, full: &str, min: usize) -> bool {
    let name = arg.split('=').next().unwrap_or(arg);
    name.len() >= min && full.starts_with(name)
}

fn inline_code_flags(base: &str) -> Option<&'static [&'static str]> {
    let flags: &[&str] = if base.starts_with("python") {
        &["-c"]
    } else if base.starts_with("perl") {
        &["-e", "-E"]
    } else if base.starts_with("ruby") {
        &["-e"]
    } else if base.starts_with("node") || base == "bun" {
        &["-e", "-p", "--eval", "--print"]
    } else if base.starts_with("php") {
        &["-r", "-B", "-R", "-E", "--run", "--process-begin", "--process-code", "--process-end"]
    } else if base.starts_with("lua") {
        &["-e"]
    } else if base == "deno" {
        &["eval"]
    } else {
        return None;
    };
    Some(flags)
}

/// `go` options that name a program to run instead of, or around, the build's own.
fn go_runs(args: &[String]) -> bool {
    args.iter().any(|arg| {
        let Some(option) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
            return false;
        };
        matches!(option.split('=').next(), Some("exec" | "toolexec" | "vettool"))
    })
}

/// Builtins that evaluate an array subscript in an argument, and with it any substitution there.
fn evaluates_subscript(base: &str, args: &[String]) -> bool {
    let subscript = args.iter().any(|a| a.contains('['));
    match base {
        "unset" | "wait" => subscript,
        "test" | "[" => subscript && args.iter().any(|a| a == "-v" || a == "-R"),
        _ => false,
    }
}

pub(crate) fn is_opaque(name: &str, base: &str, args: &[String]) -> bool {
    let shell = SHELLS.contains(&base);
    OPAQUE.contains(&base)
        || evaluates_subscript(base, args)
        || name == "."
        || (shell && has_flag(args, "-c"))
        || (base == "fish"
            && (has_flag(args, "-C") || args.iter().any(|a| long_option(a, "--command", 3) || long_option(a, "--init-command", 3))))
        || (base == "find"
            && args
                .iter()
                .any(|a| matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir" | "-delete" | "-fls") || a.starts_with("-fprint")))
        || inline_code_flags(base).is_some_and(|flags| flags.iter().any(|flag| has_flag(args, flag)))
        || (base == "git" && git::runs_or_configures(args))
        || (base == "go" && go_runs(args))
}

/// Whether a `sed` or `awk` program may run or write something, or cannot be read.
pub(crate) fn hides_script(words: &[Word]) -> bool {
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    let base = program.text.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    match base.as_str() {
        "sed" | "gsed" => scripts::sed_is_opaque(args),
        _ => base.ends_with("awk") && scripts::awk_is_opaque(args),
    }
}

/// Builtins that set a variable or rebind a command name.
pub(crate) fn sets_variables(base: &str, args: &[String]) -> bool {
    match base {
        "read" | "getopts" => true,
        "hash" => args.iter().any(|a| !a.starts_with('-') || a.contains('p')),
        "printf" => args.first().is_some_and(|a| a.starts_with("-v")),
        _ => false,
    }
}

/// The short options whose value is the next word.
fn valued_options(base: &str) -> &'static str {
    if SHELLS.contains(&base) {
        "oO"
    } else if base.starts_with("python") {
        "WX"
    } else if base.starts_with("node") || base == "bun" {
        "rC"
    } else if base.starts_with("perl") {
        "IrM"
    } else if base.starts_with("ruby") {
        "IrEC"
    } else if base.starts_with("php") {
        "d"
    } else if base.starts_with("lua") {
        "l"
    } else {
        ""
    }
}

/// Whether some argument is a program file, after the options and their values. A long option
/// without `=` may take the next word, so that word is not counted.
fn names_a_file(base: &str, args: &[String]) -> bool {
    let shell = SHELLS.contains(&base);
    let short = valued_options(base);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            return rest.next().is_some();
        }
        if arg.starts_with("--") {
            if !arg.contains('=') {
                rest.next();
            }
        } else if let Some(letters) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('+').filter(|_| shell)) {
            // A shell takes one word per letter; an interpreter takes the rest of the group.
            let skip = if shell {
                letters.chars().filter(|c| short.contains(*c)).count()
            } else {
                usize::from(letters.find(|c| short.contains(c)).is_some_and(|at| at + 1 == letters.len()))
            };
            for _ in 0..skip {
                rest.next();
            }
        } else {
            return true;
        }
    }
    false
}

/// An interpreter told to read commands from its input whatever else it runs: `-i`, or a module
/// that is a prompt.
fn prompts(base: &str, args: &[String]) -> bool {
    let python = base.starts_with("python");
    if !python && !base.starts_with("node") {
        return false;
    }
    let valued = valued_options(base);
    args.iter().enumerate().any(|(i, arg)| {
        if arg == "--interactive" {
            return true;
        }
        let Some(letters) = arg.strip_prefix('-').filter(|letters| !letters.starts_with('-')) else {
            return false;
        };
        // What follows a letter that takes a value is that value.
        let Some((at, letter)) = letters.char_indices().find(|&(_, c)| c == 'i' || (python && c == 'm') || valued.contains(c)) else {
            return false;
        };
        if letter != 'm' {
            // `-bi`: the first such letter is `i`, or a value hides the rest.
            return letter == 'i';
        }
        let module = match &letters[at + 1..] {
            "" => args.get(i + 1).map_or("", String::as_str),
            attached => attached,
        };
        matches!(module, "code" | "asyncio" | "pdb" | "IPython" | "bpython" | "ptpython")
    })
}

/// A shell or interpreter that reads its program from its input: no file operand, or `-`.
pub(crate) fn reads_program(base: &str, args: &[String]) -> bool {
    let shell = SHELLS.contains(&base);
    ["ipython", "ipython3", "bpython", "ptpython"].contains(&base)
        || ((shell || inline_code_flags(base).is_some())
            && (!names_a_file(base, args)
                || args.iter().any(|a| a == "-" || a.starts_with("/dev/") || a.starts_with("/proc/"))
                || (shell && has_flag(args, "-s"))
                || prompts(base, args)))
}

/// Programs that run other programs for someone, besides the shells, interpreters and wrappers.
const RUNNERS: &[&str] = &[
    "npx",
    "bunx",
    "pnpx",
    "uv",
    "uvx",
    "pipx",
    "find",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "cmd",
    "pwsh",
    "powershell",
    "ipython",
    "pypy",
    "pypy3",
    "ts-node",
    "tsx",
    "rscript",
    "nix-shell",
    "coproc",
    "entr",
    "hyperfine",
    "xvfb-run",
    "fakeroot",
    "gosu",
];

/// See [`crate::runs_what_it_is_given`].
pub(crate) fn runs_what_it_is_given(base: &str) -> bool {
    let lower = base.to_ascii_lowercase();
    // `bash.exe` is `bash`.
    let name = lower.strip_suffix(".exe").unwrap_or(&lower);
    runs_code(name) || crate::words::is_wrapper(name) || OPAQUE.contains(&name) || RUNNERS.contains(&name)
}

/// Whether a program is a shell or an interpreter, which runs what it is fed.
pub(crate) fn runs_code(base: &str) -> bool {
    let lower = base.to_ascii_lowercase();
    SHELLS.contains(&lower.as_str()) || inline_code_flags(&lower).is_some()
}
