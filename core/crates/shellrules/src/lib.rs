//! Purpose: the static rules that decide whether a shell command Fugue runs may go ahead without
//! asking: a strict reading of the command line, the default risk rules and the workspace's
//! `shell_ask` and `shell_allow` lists. The Rust port of `internal/shellrules`, stricter than it
//! (docs/adr/0012-core-workspace-and-shell-rules-stricter.md).
//! Owner: interaction (FUG-624).
//! Callers: `fugue-workspace`, the session grant of `fugue-claude` and, once ported, the host
//! services that run commands. It is pure:
//! no I/O, and no `Debug` output carries a command.
//!
//! The reading is a whitelist, not an imitation of a shell. Anything it does not read in exactly
//! one way (expansion, substitution, grouping, here-documents, comments, line continuation and so
//! on) is [`Rule::Unparsable`], which always asks. A rule match is a reason to ask and nothing
//! else: no verdict here is a sandbox.

mod git;
mod lex;
mod paths;
mod programs;
mod rules;
mod scripts;
mod words;

pub use rules::{inspect, is_allowed, split};

/// Whether the program `name` runs what it is given: a shell, an interpreter, a wrapper, a
/// package runner or one whose text the rules cannot read. To allow it is to allow any command.
pub fn runs_what_it_is_given(name: &str) -> bool {
    programs::runs_what_it_is_given(name)
}

#[cfg(test)]
mod tests;

/// The longest command line that is read, in bytes.
pub const MAX_COMMAND_BYTES: usize = 4096;
/// The most simple commands of one command line.
pub const MAX_SIMPLE_COMMANDS: usize = 128;

/// The highest impact an operation can cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Read,
    Write,
    Destructive,
    External,
}

impl Risk {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Destructive => "destructive",
            Self::External => "external",
        }
    }
}

/// Why a command asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    RemotePush,
    DestructiveOutside,
    DownloadPipe,
    DeployInfra,
    EnvTag,
    WorkspaceAsk,
    Unparsable,
    /// `sudo` or `doas`. The Go host has no such rule.
    Privilege,
    /// A variable set for the command or the shell. The Go host has no such rule.
    EnvAssignment,
}

impl Rule {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RemotePush => "remote_push",
            Self::DestructiveOutside => "destructive_outside",
            Self::DownloadPipe => "download_pipe",
            Self::DeployInfra => "deploy_infra",
            Self::EnvTag => "env_tag",
            Self::WorkspaceAsk => "workspace_ask",
            Self::Unparsable => "unparsable",
            Self::Privilege => "privilege",
            Self::EnvAssignment => "env_assignment",
        }
    }
}

/// One simple command of a command line. Every text is untrusted and may hold a secret.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Command {
    /// The text of the command as written.
    pub raw: String,
    /// The program, after wrappers such as `nice` are taken off; empty for a bare redirection.
    pub name: String,
    /// The last path element of `name`.
    pub base: String,
    pub args: Vec<String>,
    pub env: Vec<String>,
    /// The targets of output redirections.
    pub redirects: Vec<String>,
    /// Its output is piped into the next command.
    pub piped_to: bool,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Command").field("args", &self.args.len()).finish_non_exhaustive()
    }
}

/// Whether the environment tag of a target asks for confirmation.
pub trait TagPolicy {
    /// `true` for an unknown or empty tag too.
    fn requires_confirmation(&self, tag: &str) -> bool;
}

/// What a command is judged against.
#[derive(Clone, Copy, Default)]
pub struct Options<'a> {
    /// The canonical absolute paths of the workspace roots.
    pub roots: &'a [String],
    pub shell_ask: &'a [String],
    pub shell_allow: &'a [String],
    /// The execution target, empty when there is none.
    pub target: &'a str,
    pub env_tag: &'a str,
    /// Without a policy every target asks.
    pub tags: Option<&'a dyn TagPolicy>,
}

/// The outcome of [`inspect`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub ask: bool,
    pub risk: Risk,
    pub rule: Option<Rule>,
    /// Empty when the command line is unparsable.
    pub commands: Vec<Command>,
}

impl Verdict {
    /// Whether the command line could not be read.
    pub fn unparsable(&self) -> bool {
        self.rule == Some(Rule::Unparsable)
    }
}
