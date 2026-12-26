//! The session grant of a permission request: Claude's suggestions read into a closed set of
//! effects. Only what is read here is offered, named on the card and sent back, always for the
//! session. Anything else, or anything too wide, offers no grant; allowing once stays.

use std::path::{Path, PathBuf};

use fugue_transcript::Redactor;
use serde::{Deserialize, Serialize};

use crate::redact::mask;

/// The most of the words of a grant: the card shows that much of them whole.
const MAX_WORDS: usize = 256;
/// The most suggestions, and the most rules and directories, of one grant.
const MAX_EFFECTS: usize = 16;
/// The mode a grant may set; nothing above it.
pub(crate) const ACCEPT_EDITS: &str = "acceptEdits";
/// The one built-in tool whose every use may be granted: it reaches no file and runs nothing. A
/// bare `Read`, `Glob`, `Grep` or `LS` would reach every file of the machine.
const WHOLE_TOOL: &str = "WebSearch";
/// Trees of the kernel: what is read there is other processes and devices.
const SYSTEM_TREES: [&str; 3] = ["/proc", "/dev", "/sys"];
/// Tools whose rules name paths.
const PATH_TOOLS: [&str; 8] = ["Read", "Edit", "Write", "MultiEdit", "NotebookEdit", "Glob", "Grep", "LS"];

/// One suggestion as the CLI writes it. Its destination is read and never used.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suggested {
    #[serde(rename = "type")]
    kind: String,
    rules: Option<Vec<Rule>>,
    behavior: Option<String>,
    directories: Option<Vec<String>>,
    mode: Option<String>,
    #[serde(rename = "destination")]
    _destination: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    #[serde(rename = "toolName")]
    tool: String,
    #[serde(rename = "ruleContent", default, skip_serializing_if = "Option::is_none")]
    content: Option<String>,
}

/// One permission update as it is sent: built here, never passed through.
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum Update {
    Rules {
        behavior: &'static str,
        destination: &'static str,
        rules: Vec<Rule>,
        #[serde(rename = "type")]
        kind: &'static str,
    },
    Directories {
        destination: &'static str,
        directories: Vec<String>,
        #[serde(rename = "type")]
        kind: &'static str,
    },
    Mode {
        destination: &'static str,
        mode: &'static str,
        #[serde(rename = "type")]
        kind: &'static str,
    },
}

/// What allowing for the session does.
pub(crate) struct Grant {
    pub(crate) updates: Vec<Update>,
    /// Every effect in words, for the card.
    pub(crate) words: String,
    pub(crate) accepts_edits: bool,
}

/// Where the session works, which says what is too wide to grant.
#[derive(Default)]
pub(crate) struct Places {
    workspace: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl Places {
    pub(crate) fn new(workspace: &Path, home: Option<&Path>) -> Self {
        let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        Self { workspace: Some(real(workspace)), home: home.filter(|home| home.is_absolute()).map(real) }
    }

    /// Whether `path` is the root, the home directory or above it, above the workspace or in a
    /// tree of the kernel.
    fn wide(&self, path: &Path) -> bool {
        // A file system may not tell letter case apart. Comparing without it only refuses more.
        let fold = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
        let path = fold(path);
        path.parent().is_none()
            || SYSTEM_TREES.iter().any(|tree| path.starts_with(tree))
            || self.home.as_ref().is_some_and(|home| fold(home).starts_with(&path))
            || self.workspace.as_deref().map(fold).is_none_or(|workspace| workspace != path && workspace.starts_with(&path))
    }

    /// A directory that is exactly what it reads as, and not too wide.
    fn directory(&self, text: &str) -> bool {
        let path = Path::new(text);
        // A link, a `..` or a doubled slash would name another directory than the one shown.
        path.is_absolute() && std::fs::canonicalize(path).is_ok_and(|real| real.as_os_str() == path.as_os_str()) && !self.wide(path)
    }

    /// The pattern of a rule about files: `//` starts an absolute one, `~/` one under home, and
    /// anything else stays in the project.
    fn pattern(&self, pattern: &str) -> bool {
        if pattern.split('/').any(|part| part == "..") {
            return false;
        }
        let fixed: Vec<&str> = pattern.split('/').take_while(|part| !part.contains(['*', '?', '[', '{'])).collect();
        let fixed = fixed.join("/");
        if pattern.starts_with("//") {
            let base = Path::new(fixed.trim_start_matches('/'));
            !self.wide(&Path::new("/").join(base))
        } else if pattern.starts_with("~/") {
            let below = fixed.trim_start_matches('~').trim_start_matches('/');
            self.home.as_ref().is_some_and(|home| !self.wide(&home.join(below)))
        } else if pattern.starts_with('~') {
            false
        } else {
            // A lone slash is the whole of something.
            !pattern.starts_with('/') || !fixed.trim_matches('/').is_empty()
        }
    }
}

/// Text the card shows as it is, and that cannot read as two effects.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| (c == ' ' || c.is_ascii_graphic()) && c != ';' && c != '\\')
}

/// An MCP tool named in full, not a whole server.
fn one_mcp_tool(tool: &str) -> bool {
    tool.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")).is_some_and(|(server, name)| !server.is_empty() && !name.is_empty())
}

/// A rule of `Bash` is offered for one command of a program that is named plainly and is not
/// one `shellrules` knows to run what it is given. `:*` after the name is the CLI's "and any
/// arguments".
fn one_program(content: &str) -> bool {
    let first = content.split(' ').next().unwrap_or_default();
    let name = first.strip_suffix(":*").unwrap_or(first);
    !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.+".contains(c))
        && !fugue_shellrules::runs_what_it_is_given(name)
        // An operator would bring a second program that was not looked at.
        && !content.contains(['&', '|', '<', '>', '`', '$'])
}

/// A rule of `WebFetch` is offered for one host.
fn one_host(content: &str) -> bool {
    content
        .strip_prefix("domain:")
        .is_some_and(|host| !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
}

fn rule_words(rule: &Rule, places: &Places) -> Option<String> {
    let tool = rule.tool.as_str();
    if tool.is_empty() || !tool.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let Some(content) = rule.content.as_deref() else {
        return (tool == WHOLE_TOOL || one_mcp_tool(tool)).then(|| format!("every {tool} call"));
    };
    // Only wildcards, or one before anything else, is the whole tool.
    let whole = content.trim_matches(['*', ':', ' ']).is_empty() || content.starts_with('*');
    // Only what is listed here: a rule of another tool is not understood.
    let offered = match tool {
        "Bash" => one_program(content),
        "WebFetch" => one_host(content),
        _ => PATH_TOOLS.contains(&tool) && places.pattern(content),
    };
    (plain(content) && !whole && offered).then(|| format!("{tool}({content})"))
}

fn update(suggested: Suggested, places: &Places, words: &mut Vec<String>) -> Option<Update> {
    let Suggested { kind, rules, behavior, directories, mode, _destination: _ } = suggested;
    let destination = "session";
    match (kind.as_str(), rules, behavior.as_deref(), directories, mode.as_deref()) {
        ("addRules", Some(rules), Some("allow"), None, None) if !rules.is_empty() => {
            for rule in &rules {
                words.push(rule_words(rule, places)?);
            }
            Some(Update::Rules { behavior: "allow", destination, rules, kind: "addRules" })
        }
        ("addDirectories", None, None, Some(directories), None) if !directories.is_empty() => {
            for directory in &directories {
                if !plain(directory) || !places.directory(directory) {
                    return None;
                }
                words.push(format!("read files in {directory}, and change them when edits are allowed"));
            }
            Some(Update::Directories { destination, directories, kind: "addDirectories" })
        }
        ("setMode", None, None, None, Some(ACCEPT_EDITS)) => {
            // The mode also lets the CLI run its file commands, `rm` and `sed` among them.
            words.push("edit, move and delete files in the working directory without asking".to_owned());
            Some(Update::Mode { destination, mode: ACCEPT_EDITS, kind: "setMode" })
        }
        _ => None,
    }
}

impl Grant {
    /// `None` when any part is unknown, removes or denies, sets another mode, is too wide, holds
    /// what would be masked or does not fit on the card whole.
    pub(crate) fn read(suggestions: &str, places: &Places, redactor: &dyn Redactor) -> Option<Self> {
        let suggested: Vec<Option<Suggested>> = serde_json::from_str(suggestions).ok()?;
        if suggested.len() > MAX_EFFECTS {
            return None;
        }
        let (mut updates, mut words) = (Vec::new(), Vec::new());
        for one in suggested.into_iter().flatten() {
            updates.push(update(one, places, &mut words)?);
        }
        if words.is_empty() || words.len() > MAX_EFFECTS {
            return None;
        }
        let words = format!("This session: {}", words.join("; "));
        let mut shown = words.clone();
        mask(redactor, &mut shown);
        let accepts_edits = updates.iter().any(|update| matches!(update, Update::Mode { .. }));
        (shown == words && words.len() <= MAX_WORDS).then_some(Self { updates, words, accepts_edits })
    }
}
