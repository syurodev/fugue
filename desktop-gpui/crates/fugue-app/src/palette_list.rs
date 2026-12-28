//! What the palette lists for a query (FUG-431): pure, no GPUI. The command list comes from the registry and the
//! facts; the Quick Open list comes from the store's flattened tree, and is never read while the vault gate stands.

use fugue_store::{QuickEntry, QuickTarget, RowState};
use gpui_kit_assets::IconName as Lucide;

use crate::palette_commands::{listed, Availability, Facts};
use crate::palette_match::{rank, rank_keeping, Field, MAX_ROWS};

/// The two faces of the one overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Commands,
    QuickOpen,
}

/// What a row does when picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Command(&'static str),
    Session(String),
    Workspace(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) pick: Pick,
    pub(crate) title: String,
    /// The second text: a session's workspace, a workspace's session count; empty for a command.
    pub(crate) detail: String,
    /// Char positions the query matched, in `detail` when `in_detail`, else in `title`.
    pub(crate) positions: Vec<usize>,
    pub(crate) in_detail: bool,
    pub(crate) shortcut: Option<&'static str>,
    /// A command's own icon; sessions and workspaces get the kind's.
    pub(crate) icon: Option<Lucide>,
    /// Why a greyed command cannot run now.
    pub(crate) off: Option<&'static str>,
    pub(crate) state: Option<RowState>,
    /// The host's status line of a session: the age alone for an idle one.
    pub(crate) status: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    /// At most `MAX_ROWS`.
    pub(crate) rows: Vec<Row>,
    /// How many items matched before the cap.
    pub(crate) total: usize,
    /// A line that explains why the list is short or empty because of the vault gate.
    pub(crate) notice: Option<&'static str>,
}

pub(crate) const LOCKED_COMMANDS_NOTICE: &str = "The vault is locked: only commands that work while locked are listed.";
pub(crate) const LOCKED_QUICK_OPEN_NOTICE: &str =
    "Quick Open is unavailable while the vault is locked. Unlock the vault to jump to sessions and workspaces.";

pub(crate) fn command_listing(facts: &Facts, query: &str) -> Listing {
    let all = listed(facts);
    // The group and the search words are what a title does not say ("fullscreen" finds Maximize).
    let words: Vec<String> = all.iter().map(|(spec, _, _)| format!("{} {}", spec.group, spec.keywords)).collect();
    let (hits, total) = rank(query, all.len(), |i| (all[i].1, words[i].as_str()));
    let rows = hits
        .into_iter()
        .map(|hit| {
            let (spec, title, availability) = &all[hit.index];
            Row {
                pick: Pick::Command(spec.id),
                title: (*title).to_owned(),
                detail: String::new(),
                icon: Some(spec.icon),
                positions: if hit.field == Field::Primary { hit.positions } else { Vec::new() },
                in_detail: false,
                shortcut: spec.shortcut,
                off: match availability {
                    Availability::Off(reason) => Some(*reason),
                    Availability::Ready | Availability::Hidden => None,
                },
                state: None,
                status: String::new(),
            }
        })
        .collect();
    Listing { rows, total, notice: facts.gated.then_some(LOCKED_COMMANDS_NOTICE) }
}

/// Quick Open's list. While `gated` the entries are not even asked for: no title, workspace name or status can reach
/// the list, whatever the tree holds.
pub(crate) fn quick_listing(gated: bool, entries: impl FnOnce() -> Vec<QuickEntry>, query: &str) -> Listing {
    if gated {
        return Listing { notice: Some(LOCKED_QUICK_OPEN_NOTICE), ..Listing::default() };
    }
    let all = entries();
    let texts = |i: usize| (all[i].title.as_str(), all[i].workspace.as_str());
    let (hits, total) = rank_keeping(query, all.len(), texts, |i| all[i].found);
    let rows = hits
        .into_iter()
        .map(|hit| {
            let entry = &all[hit.index];
            let (pick, detail) = match &entry.target {
                QuickTarget::Session(id) => (Pick::Session(id.clone()), entry.workspace.clone()),
                QuickTarget::Workspace(id) => (Pick::Workspace(id.clone()), entry.sessions.map(sessions_label).unwrap_or_default()),
            };
            Row {
                pick,
                title: entry.title.clone(),
                detail,
                in_detail: hit.field == Field::Secondary,
                positions: hit.positions,
                shortcut: None,
                off: None,
                icon: None,
                state: entry.state,
                status: entry.status_line.clone(),
            }
        })
        .collect();
    Listing { rows, total, notice: None }
}

fn sessions_label(count: usize) -> String {
    if count == 1 {
        "1 session".to_owned()
    } else {
        format!("{count} sessions")
    }
}

/// "Showing 50 of 312" when the cap hid rows.
pub(crate) fn capped(listing: &Listing) -> Option<(usize, usize)> {
    (listing.total > MAX_ROWS).then_some((listing.rows.len(), listing.total))
}

#[cfg(test)]
#[path = "palette_list_tests.rs"]
mod tests;
