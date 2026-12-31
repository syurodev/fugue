//! What the composer's two caret menus read (FUG-579): the host's slash command menu, one folder of a workspace and a
//! search of its file names. Rows, order, groups and disabled reasons are the host's; nothing here derives a rule.
//! Command and file names are untrusted text, drawn as plain text and never acted on by themselves.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{LazyLock, Mutex, PoisonError};

use tokio::sync::oneshot;

use super::client::HostClient;
use super::error::LinkError;
use super::methods::{FIND_WORKSPACE_FILES_RPC, GET_COMMAND_MENU_RPC, LIST_WORKSPACE_DIR_RPC};
use super::pb::vendors as pb;
use super::pb::workspace::{FindWorkspaceFilesRequest, FindWorkspaceFilesResponse, ListWorkspaceDirRequest, NamedInSession};
use super::session_tree::VendorKind;

/// The longest slash query or file search the host takes, in bytes.
pub const MAX_MENU_QUERY_BYTES: usize = 256;

/// How many matches one search asks for: results of the workspace's other folders are dropped after.
const FIND_LIMIT: i32 = 200;

/// What the slash menu is asked for. A session names itself; a draft names its vendor and folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandQuery {
    pub session_id: String,
    pub vendor: Option<VendorKind>,
    pub workspace_id: String,
    pub root_name: String,
    pub query: String,
    /// The slash word is not at the start of the prompt.
    pub mid_prompt: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandRow {
    pub key: String,
    /// No leading slash.
    pub name: String,
    pub description: String,
    pub disabled: bool,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandGroup {
    pub label: String,
    pub rows: Vec<CommandRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandMenu {
    /// A line above the groups that is not a row; empty for none.
    pub note: String,
    pub groups: Vec<CommandGroup>,
    /// False when there is nothing to draw.
    pub show: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirItem {
    pub name: String,
    pub is_dir: bool,
    pub ignored: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundPath {
    pub root_name: String,
    /// Root-relative, slash-separated.
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub files: Vec<FoundPath>,
    /// Some folder has more files than the host indexes; for a named search, more files match than are given.
    pub truncated: bool,
    /// A named search could not look everywhere and found nothing.
    pub unfinished: bool,
    /// A named search is not sure enough for its file to open without being picked.
    pub confirm: bool,
}

/// What one menu read asks.
#[derive(Clone, PartialEq, Eq)]
pub enum MenuRead {
    Commands(CommandQuery),
    Dir {
        workspace_id: String,
        root_name: String,
        path: String,
    },
    Find {
        workspace_id: String,
        query: String,
    },
    /// Not a caret menu: the files a name pressed in the transcript may mean (FUG-710).
    Named {
        /// The window that asks: its newer search drops the older call.
        asker: u64,
        session_id: String,
        workspace_id: String,
        root_name: String,
        item_id: String,
        name: String,
    },
}

/// What it answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAnswer {
    Commands(CommandMenu),
    Dir(Vec<DirItem>),
    Found(Found),
}

impl From<pb::GetCommandMenuResponse> for CommandMenu {
    fn from(r: pb::GetCommandMenuResponse) -> Self {
        let row = |r: pb::CommandMenuRow| CommandRow {
            key: r.key,
            name: r.name,
            description: r.description,
            disabled: r.disabled,
            reason: r.reason,
        };
        let groups = r.groups.into_iter().map(|g| CommandGroup { label: g.label, rows: g.rows.into_iter().map(row).collect() }).collect();
        Self { note: r.note, groups, show: r.show }
    }
}

impl HostClient {
    pub async fn menu_read(&self, read: MenuRead) -> Result<MenuAnswer, LinkError> {
        match read {
            MenuRead::Commands(q) => {
                let vendor = q.vendor.map_or(pb::Vendor::Unspecified, super::composer::vendor_pb);
                let request = pb::GetCommandMenuRequest {
                    session_id: q.session_id,
                    vendor: vendor as i32,
                    workspace_id: q.workspace_id,
                    root_name: q.root_name,
                    query: q.query,
                    mid_prompt: q.mid_prompt,
                };
                Ok(MenuAnswer::Commands(self.unary(&GET_COMMAND_MENU_RPC, &request).await?.into()))
            }
            MenuRead::Dir { workspace_id, root_name, path } => {
                let request = ListWorkspaceDirRequest { workspace_id, root_name, path };
                let entries = self.unary(&LIST_WORKSPACE_DIR_RPC, &request).await?.entries;
                let item = |e: super::pb::workspace::DirEntry| DirItem { is_dir: e.kind == "dir", name: e.name, ignored: e.ignored };
                Ok(MenuAnswer::Dir(entries.into_iter().map(item).collect()))
            }
            MenuRead::Find { workspace_id, query } => {
                let request = FindWorkspaceFilesRequest { workspace_id, query, limit: FIND_LIMIT, ..Default::default() };
                let response = self.unary(&FIND_WORKSPACE_FILES_RPC, &request).await?;
                let files = response.files.into_iter().map(|f| FoundPath { root_name: f.root_name, path: f.path }).collect();
                Ok(MenuAnswer::Found(Found { files, truncated: response.truncated, ..Default::default() }))
            }
            MenuRead::Named { asker, session_id, workspace_id, root_name, item_id, name } => {
                let named = Some(NamedInSession { session_id, item_id, root_name: root_name.clone() });
                let request = FindWorkspaceFilesRequest { workspace_id, query: name.clone(), limit: 0, named };
                let asked = self.unary(&FIND_WORKSPACE_FILES_RPC, &request);
                let response = unless_asked_again(asker, asked).await.ok_or(LinkError::Unavailable)??;
                Ok(MenuAnswer::Found(named_found(&root_name, &name, response)))
            }
        }
    }
}

/// The named search each window waits for.
static LOOKING: LazyLock<Mutex<HashMap<u64, oneshot::Sender<()>>>> = LazyLock::new(Default::default);

/// `call`, dropped as soon as `asker` asks again: the host then stops looking. `None` when it was.
async fn unless_asked_again<T>(asker: u64, call: impl Future<Output = T>) -> Option<T> {
    let (newer, mut older) = oneshot::channel();
    // The sender of the search before is dropped here, which ends it.
    LOOKING.lock().unwrap_or_else(PoisonError::into_inner).insert(asker, newer);
    tokio::select! {
        answered = call => Some(answered),
        _ = &mut older => None,
    }
}

/// The answer of a named search. A host that did not read `named` has ranked the name as typed words: only the
/// files whose path ends with it on whole parts count, and with none left the path as written is opened.
fn named_found(root_name: &str, asked: &str, response: FindWorkspaceFilesResponse) -> Found {
    let mut name = asked;
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    let ends = |path: &str| path.strip_suffix(name).is_some_and(|head| head.is_empty() || head.ends_with('/'));
    let files = response.files.into_iter().filter(|file| response.named || ends(&file.path));
    let mut files: Vec<FoundPath> = files.map(|file| FoundPath { root_name: file.root_name, path: file.path }).collect();
    // What an older host's index left out may hold a namesake.
    let unsure = !response.named && response.truncated && !files.is_empty();
    if !response.named && files.is_empty() {
        files.push(FoundPath { root_name: root_name.to_owned(), path: asked.to_owned() });
    }
    Found { files, truncated: response.named && response.truncated, unfinished: response.unfinished, confirm: response.confirm || unsure }
}

#[cfg(test)]
#[path = "composer_menu_tests.rs"]
mod tests;
