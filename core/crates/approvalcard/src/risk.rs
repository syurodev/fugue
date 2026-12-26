//! How risky a vendor's request looks when it says nothing itself. The port of
//! `approval_card_risk.go`, raised (never lowered) by the shell rules. It colours a card; it
//! allows nothing.

use fugue_shellrules::{inspect, Options, Rule};

use crate::preview::display_input;
use crate::reading;
use crate::view::View;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Level {
    Unknown,
    Medium,
    High,
}

/// The level of a relayed confirm request: the higher of what its input and its summary say.
pub(crate) fn relayed_level(view: &View) -> Level {
    let input = display_input(&view.detail);
    let detail = match &input.found {
        Some(("command", command)) => shell_level(command, &view.env_tag),
        Some((_, file_path)) => path_level(file_path),
        None if !input.object && !view.detail.trim().is_empty() => shell_level(&view.detail, &view.env_tag),
        None => Level::Unknown,
    };
    detail.max(summary_level(view))
}

/// Without an input the summary is what is asked. Beside one it is a description, so only a high
/// impact it names counts: prose is no command line.
fn summary_level(view: &View) -> Level {
    let summary = view.summary.trim();
    // A vendor's summary may read `method: command`.
    let after_method = summary.split_once(": ").filter(|(method, _)| !method.contains(char::is_whitespace));
    let texts = [Some(summary), after_method.map(|(_, rest)| rest)];
    let level = texts.into_iter().flatten().map(|text| shell_level(text, &view.env_tag)).max().unwrap_or(Level::Unknown);
    if view.detail.trim().is_empty() || level == Level::High {
        level
    } else {
        Level::Unknown
    }
}

/// The classifier of the Go host, raised by the shell rules and, for what they cannot read, by a
/// lenient reading.
pub(crate) fn shell_level(command: &str, env_tag: &str) -> Level {
    command_level(command).max(rules_level(command, env_tag))
}

/// What the strict reading of the shell rules adds. Nothing is a workspace root here, so a
/// removal of an absolute path counts as outside.
fn rules_level(command: &str, env_tag: &str) -> Level {
    match inspect(command, &Options { env_tag, ..Options::default() }).rule {
        Some(Rule::RemotePush | Rule::DownloadPipe | Rule::DeployInfra | Rule::DestructiveOutside | Rule::Privilege) => Level::High,
        Some(Rule::Unparsable | Rule::EnvAssignment) => reading::read(command),
        Some(Rule::EnvTag | Rule::WorkspaceAsk) | None => Level::Unknown,
    }
}

fn lower(text: &str) -> String {
    text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

/// The last element of a path, as Go's `path.Base`.
fn base(path: &str) -> &str {
    if path.is_empty() {
        return ".";
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

pub(crate) fn command_level(command: &str) -> Level {
    let lowered = lower(command);
    let dangerous = [":(){", ">/dev/sd", "> /dev/sd", ">/dev/nvme", "> /dev/nvme"];
    if pipes_to_shell(&lowered) || dangerous.iter().any(|pattern| lowered.contains(pattern)) {
        return Level::High;
    }
    segments(command).into_iter().map(segment_level).max().unwrap_or(Level::Unknown)
}

fn pipes_to_shell(lowered: &str) -> bool {
    const SHELLS: [&str; 10] = ["sh", "bash", "zsh", "dash", "ksh", "ash", "python", "python3", "perl", "ruby"];
    let bytes = lowered.as_bytes();
    let mut at = 0;
    // Where the word after the last pipe ends, with and without its closing slashes. Pipes inside
    // one word share it, so a long word of pipes is read once.
    let (mut end, mut name_end) = (0, 0);
    while at < bytes.len() {
        if bytes[at] == b'|' {
            if bytes.get(at + 1) == Some(&b'|') {
                at += 2;
                continue;
            }
            let rest = lowered.get(at + 1..).unwrap_or_default().trim_start();
            let start = lowered.len() - rest.len();
            if start >= end {
                end = start + rest.find(char::is_whitespace).unwrap_or(rest.len());
                name_end = start + lowered.get(start..end).unwrap_or_default().trim_end_matches('/').len();
            }
            // The last element of the word is a shell's name.
            let word = lowered.get(start..name_end).unwrap_or_default();
            if SHELLS.iter().any(|name| word.strip_suffix(name).is_some_and(|before| before.is_empty() || before.ends_with('/'))) {
                return true;
            }
        }
        at += 1;
    }
    false
}

/// The command split on unquoted `;`, `&&`, `||`, `|`, `&` and newlines.
fn segments(command: &str) -> Vec<&str> {
    let bytes = command.as_bytes();
    let mut out = Vec::new();
    let mut quote = None;
    let (mut start, mut at) = (0, 0);
    let mut push = |from: usize, to: usize| {
        let segment = command.get(from..to).unwrap_or_default().trim();
        if !segment.is_empty() {
            out.push(segment);
        }
    };
    while at < bytes.len() {
        let c = bytes[at];
        if let Some(open) = quote {
            if c == open && (open == b'\'' || at == 0 || bytes[at - 1] != b'\\') {
                quote = None;
            }
        } else if c == b'\'' || c == b'"' {
            quote = Some(c);
        } else if matches!(c, b';' | b'\n' | b'|' | b'&') {
            push(start, at);
            if (c == b'|' || c == b'&') && bytes.get(at + 1) == Some(&c) {
                at += 1;
            }
            start = at + 1;
        }
        at += 1;
    }
    push(start, bytes.len());
    out
}

fn segment_level(segment: &str) -> Level {
    let tokens: Vec<&str> = segment.split_whitespace().collect();
    let mut level = redirect_level(&tokens);
    let mut at = 0;
    // Assignments and the programs that only start another one.
    while let Some(token) = tokens.get(at) {
        if token.contains('=') && !token.starts_with('-') && !token.starts_with('/') {
            at += 1;
            continue;
        }
        match base(token) {
            "sudo" | "doas" => level = Level::High,
            "env" | "command" | "nohup" | "exec" => {}
            _ => break,
        }
        at += 1;
    }
    let Some(program) = tokens.get(at) else { return level };
    let name = lower(base(unquote(program)));
    let args = &tokens[at + 1..];
    level = level.max(program_level(&name, args));
    if mutates(&name, args) {
        let paths = args.iter().filter(|a| !a.starts_with('-') && **a != ">" && **a != ">>");
        level = paths.map(|a| path_level(a)).fold(level, Level::max);
    }
    level
}

fn redirect_level(tokens: &[&str]) -> Level {
    let mut level = Level::Unknown;
    for (at, token) in tokens.iter().enumerate() {
        let target = if matches!(*token, ">" | ">>" | "1>" | "1>>" | "2>" | "2>>") {
            tokens.get(at + 1).copied()
        } else if let Some(attached) = token.strip_prefix(">>") {
            Some(attached)
        } else {
            token.strip_prefix('>').filter(|attached| !attached.is_empty())
        };
        level = level.max(target.map_or(Level::Unknown, path_level));
    }
    level
}

fn high_if(high: bool) -> Level {
    if high {
        Level::High
    } else {
        Level::Unknown
    }
}

/// Whether a short flag cluster holds one of `letters`.
fn short_flag(arg: &str, letters: &[char]) -> bool {
    !arg.starts_with("--") && arg.strip_prefix('-').is_some_and(|flags| flags.contains(letters))
}

fn program_level(name: &str, args: &[&str]) -> Level {
    let has = |wanted: &[&str]| args.iter().any(|a| wanted.contains(a));
    match name {
        "curl" | "wget" | "nc" | "netcat" | "ncat" | "ssh" | "scp" | "rsync" | "sftp" | "ftp" | "telnet" | "socat" => Level::High,
        "shred" | "wipefs" | "fdisk" | "parted" => Level::High,
        _ if name.starts_with("mkfs") => Level::High,
        "rm" => {
            let flags = || args.iter().take_while(|a| **a != "--");
            let recursive = flags().any(|a| *a == "--recursive" || short_flag(a, &['r', 'R']));
            let force = flags().any(|a| *a == "--force" || short_flag(a, &['f']));
            high_if(recursive && force)
        }
        "dd" => high_if(args.iter().any(|a| lower(a).starts_with("if="))),
        "chmod" => high_if(has(&["777", "0777", "a+rwx"])),
        "chown" => high_if(has(&["-R", "--recursive"])),
        "git" => {
            let rest = args.get(1..).unwrap_or_default();
            high_if(match args.first().copied() {
                Some("reset") => rest.contains(&"--hard"),
                Some("push") => rest.iter().any(|a| matches!(*a, "--force" | "-f" | "--force-with-lease")),
                Some("clean") => rest.iter().any(|a| *a == "--force" || short_flag(a, &['f'])),
                _ => false,
            })
        }
        _ => Level::Unknown,
    }
}

fn mutates(name: &str, args: &[&str]) -> bool {
    match name {
        "cp" | "mv" | "touch" | "mkdir" | "tee" | "ln" | "install" | "rm" | "chmod" | "chown" | "truncate" => true,
        "sed" => args.iter().any(|a| a.starts_with("-i") || *a == "--in-place"),
        _ => false,
    }
}

fn unquote(token: &str) -> &str {
    let inner = |quote: char| token.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote));
    inner('"').or_else(|| inner('\'')).unwrap_or(token)
}

pub(crate) fn path_level(raw: &str) -> Level {
    let path = unquote(raw.trim());
    if path.is_empty() {
        return Level::Unknown;
    }
    let normal = path.replace('\\', "/");
    let system = ["/etc", "/usr", "/bin", "/sbin", "/lib", "/boot", "/dev", "/proc", "/sys", "/root", "/var", "/opt"];
    let high = normal == "~"
        || normal.starts_with("~/")
        || normal.contains(".git/hooks")
        || normal.contains("/.ssh/")
        || normal.starts_with(".ssh/")
        || normal == ".ssh"
        || normal.split('/').any(|part| part == "..")
        || system.iter().any(|root| normal.strip_prefix(root).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')));
    if high {
        return Level::High;
    }
    let name = base(path);
    if name.starts_with('.') && name != "." && name != ".." {
        Level::Medium
    } else {
        Level::Unknown
    }
}
