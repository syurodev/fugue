//! The stored words of a work item and the limits of its texts and identifiers.

/// The most checklist steps of one item.
pub const MAX_STEPS: usize = 100;
/// The most characters of one step.
pub const MAX_STEP_CHARS: usize = 300;
/// The most bytes of one note.
pub const MAX_NOTE_BYTES: usize = 64 * 1024;
/// The most characters of the title of a local item.
pub const MAX_TITLE_CHARS: usize = 500;
/// The page size of a list, and the most one page holds.
pub const DEFAULT_LIST_LIMIT: usize = 200;

/// The most bytes of a workspace, item or step id.
pub(crate) const MAX_ID_BYTES: usize = 256;
/// The most bytes of what a link points at.
pub(crate) const MAX_TARGET_REF_BYTES: usize = 8 * 1024;
/// The most roots one call may name.
/// The most roots of one item.
pub const MAX_ROOTS: usize = 256;
/// The most bytes of the name of a root.
/// The most bytes of one root name.
pub const MAX_ROOT_NAME_BYTES: usize = 512;
/// The most bytes of a Jira site: a DNS name is no longer.
pub(crate) const MAX_SITE_BYTES: usize = 253;

/// An enum stored and carried as a word.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($(#[$variant_doc:meta])* $variant:ident = $word:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($(#[$variant_doc])* $variant,)+
        }

        impl $name {
            /// The stored word.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $word,)+
                }
            }

            /// The value of a stored word.
            pub fn parse(word: &str) -> Option<Self> {
                match word {
                    $($word => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

words! {
    /// Whether an item is a Jira issue or local to Fugue.
    Kind {
        /// Backed by a Jira issue.
        Jira = "jira",
        /// Local to Fugue.
        Local = "local",
    }
}

words! {
    /// The three groups items are listed and filtered by.
    StatusCategory {
        /// Not started.
        Todo = "todo",
        /// Under way.
        InProgress = "in_progress",
        /// Completed.
        Done = "done",
    }
}

words! {
    /// How a Jira snapshot was obtained.
    SnapshotSource {
        /// Fetched with Jira OAuth.
        OAuth = "oauth",
        /// Read from the result of a tool call in a session.
        Transcript = "transcript",
    }
}

words! {
    /// What a link points at.
    LinkTargetKind {
        /// A vendor session.
        Session = "session",
        /// A team.
        Team = "team",
        /// A git branch.
        Branch = "branch",
        /// A pull request.
        Pr = "pr",
    }
}

words! {
    /// What produced a link or a dismissal.
    LinkSource {
        /// A prompt of the user.
        Prompt = "prompt",
        /// A call of a configured Jira read tool.
        McpRead = "mcp_read",
        /// The branch of a workspace root.
        Branch = "branch",
        /// The title or head branch of a pull request.
        Pr = "pr",
        /// An agent message or other tool output.
        Mention = "mention",
        /// The user linked or dismissed it.
        Manual = "manual",
        /// An approved team proposal.
        TeamProposal = "team_proposal",
        /// An approved team task.
        TeamTask = "team_task",
    }
}

words! {
    /// The life of a soft link.
    LinkState {
        /// Linked.
        Linked = "linked",
        /// Mentioned, not confirmed.
        Suggested = "suggested",
        /// Dismissed by the user: only the user links it again.
        Dismissed = "dismissed",
    }
}
