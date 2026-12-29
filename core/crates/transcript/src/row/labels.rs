//! The verbs a work item reads as, their labels, and the wording a client would otherwise write.

pub(crate) const VERB_READ: &str = "read";
pub(crate) const VERB_EDITED: &str = "edited";
pub(crate) const VERB_CREATED: &str = "created";
pub(crate) const VERB_DELETED: &str = "deleted";
pub(crate) const VERB_SEARCHED: &str = "searched";
pub(crate) const VERB_LISTED: &str = "listed";
pub(crate) const VERB_RAN: &str = "ran";
pub(crate) const VERB_FETCHED: &str = "fetched";
pub(crate) const VERB_WEB: &str = "web";
pub(crate) const VERB_SUBAGENT: &str = "subagent";
pub(crate) const VERB_PLAN: &str = "plan";
pub(crate) const VERB_APPROVAL: &str = "approval";
pub(crate) const VERB_QUESTION: &str = "question";
pub(crate) const VERB_HOOK: &str = "hook";
pub(crate) const VERB_CALLED: &str = "called";
pub(crate) const VERB_THOUGHT: &str = "thought";

pub(crate) const TEXT_RUNNING: &str = "Running";
pub(crate) const TEXT_IN_BACKGROUND: &str = "In background";
/// The verb of a call whose result never came: it may have run, to its end or not.
pub(crate) const LABEL_NO_RESULT: &str = "No result for";
pub(crate) const LABEL_LOADING_DETAIL: &str = "Loading\u{2026}";
pub(crate) const LABEL_LOAD_FAILED: &str = "Could not load it.";
pub(crate) const LABEL_THINKING: &str = "Thinking\u{2026}";
pub(crate) const LABEL_COMPACTING: &str = "Compacting context\u{2026}";
pub(crate) const LABEL_COMPACT_FAILED: &str = "Compaction did not finish";
pub(crate) const LABEL_LOCKED: &str = "locked";
pub(crate) const LABEL_OPEN: &str = "Open";
pub(crate) const LABEL_OPEN_RUN: &str = "Open subagent";
/// The right-hand cell of a subagent row whose report stands on a row of its own.
pub(crate) const LABEL_REPORT_SENT: &str = "report sent as a message";
pub(crate) const LABEL_PARTIAL: &str = "partial";
pub(crate) const LABEL_OVERLAPPED: &str = "overlapped";
pub(crate) const NOTE_FILES_SHORT: &str = "The list is shorter than the count: the snapshot left files out.";
pub(crate) const NOTE_CUT: &str = "Only the first part of this message is shown.";
pub(crate) const LABEL_SHOW_MORE: &str = "Show more";
pub(crate) const LABEL_COPY_MARKDOWN: &str = "Copy markdown";
pub(crate) const LABEL_COPIED: &str = "Copied";
pub(crate) const NOTE_LOCKED: &str = "Locked. Unlock the vault to read this message.";
pub(crate) const NOTE_LOADING: &str = "Loading\u{2026}";

/// The label of a verb on a row, in its running form while the item works.
pub(crate) fn verb_label(verb: &str, running: bool) -> &'static str {
    if running {
        match verb {
            VERB_READ => return "Reading",
            VERB_SEARCHED => return "Searching",
            VERB_LISTED => return "Listing",
            VERB_RAN => return TEXT_RUNNING,
            VERB_FETCHED => return "Fetching",
            VERB_WEB => return "Searching the web",
            VERB_SUBAGENT => return "Running subagent",
            _ => {}
        }
    }
    match verb {
        VERB_READ => "Read",
        VERB_EDITED => "Edited",
        VERB_CREATED => "Created",
        VERB_DELETED => "Deleted",
        VERB_SEARCHED => "Searched",
        VERB_LISTED => "Listed",
        VERB_RAN => "Ran",
        VERB_FETCHED => "Fetched",
        VERB_WEB => "Searched the web",
        VERB_SUBAGENT => "Ran subagent",
        VERB_PLAN => "Updated plan",
        VERB_APPROVAL => "Waiting for approval",
        VERB_QUESTION => "Asked you",
        VERB_HOOK => "Hook",
        _ => "Called",
    }
}

/// The line of a fold of four or more neighbours of one verb.
pub fn summary_label(verb: &str, count: i64) -> String {
    let (action, noun) = match verb {
        VERB_READ => ("Read", "files"),
        VERB_EDITED => ("Edited", "files"),
        VERB_CREATED => ("Created", "files"),
        VERB_DELETED => ("Deleted", "files"),
        VERB_SEARCHED => ("Searched", "times"),
        VERB_LISTED => ("Listed", "folders"),
        VERB_RAN => ("Ran", "commands"),
        VERB_FETCHED => ("Fetched", "pages"),
        VERB_WEB => ("Searched the web", "times"),
        VERB_HOOK => ("Ran", "hooks"),
        _ => ("Used", "tools"),
    };
    let noun = if count == 1 { noun.strip_suffix('s').unwrap_or(noun) } else { noun };
    format!("{action} {count} {noun}")
}

/// The pill of a group with failed calls; empty when none failed.
pub(crate) fn failed_label(failed: i64) -> String {
    if failed <= 0 {
        return String::new();
    }
    format!("{failed} failed")
}
