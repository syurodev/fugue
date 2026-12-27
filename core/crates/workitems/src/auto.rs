//! The writes a host makes by itself from text it was not asked to trust: the item of an issue
//! and the links to it, in one transaction, committed only while the vault is as it was when the
//! reading of that text began. So nothing is left half made, and nothing is made after a lock.

use fugue_storage::db_error;

use crate::create::Issue;
use crate::error::{invalid, Failure};
use crate::input::DismissInput;
use crate::journal::{self, change_kind};
use crate::links::{find, insert, named, new_link, update};
use crate::read::item_head;
use crate::seal::Access;
use crate::store::{commit, WorkItems};
use crate::types::{LinkSource, LinkState, LinkTargetKind};

/// The item an automatic link is made to.
pub enum AutoItem {
    /// One that is there.
    There(String),
    /// The item of a Jira issue, made if there is none.
    Jira {
        /// The workspace a new item is of.
        workspace_id: String,
        /// The site of the issue.
        site: String,
        /// Its key.
        key: String,
    },
}

/// The links to make, all from one source and in one state.
pub struct AutoLink {
    /// What is linked.
    pub item: AutoItem,
    /// What it is linked to.
    pub targets: Vec<(LinkTargetKind, String)>,
    /// What the links say made them.
    pub source: LinkSource,
    /// Linked or suggested.
    pub state: LinkState,
}

impl WorkItems {
    /// Makes the links that are not there and confirms the suggested ones; a link that is there
    /// is left alone otherwise. `under` is the vault as the caller found it: nothing is written
    /// unless it was unlocked and has not been locked since. Says whether an item was made.
    pub async fn link_automatically(&self, link: AutoLink, under: fugue_vault::Snapshot) -> Result<bool, Failure> {
        let AutoLink { item, targets, source, state } = link;
        if state == LinkState::Dismissed {
            return Err(invalid("link state must be linked or suggested"));
        }
        let item = match item {
            AutoItem::There(item_id) => Ok(item_id),
            AutoItem::Jira { workspace_id, site, key } => Err(Issue::checked(&workspace_id, &site, &key)?),
        };
        self.db(move |parts, conn| {
            let access = Access::under(parts, under);
            access.require_unlocked()?;
            let tx = conn.transaction().map_err(|err| db_error("begin automatic link", err))?;
            let now = parts.clock.now();
            let mut changes = Vec::new();
            let (item_id, made) = match item {
                Ok(item_id) => (item_id, false),
                Err(issue) => match issue.find(&tx)? {
                    Some(item_id) => (item_id, false),
                    None => {
                        let (item_id, change) = issue.insert(parts, &tx, now)?;
                        changes.push(change);
                        (item_id, true)
                    }
                },
            };
            let (workspace_id, _) = item_head(&tx, &item_id)?;
            for (target_kind, target_ref) in targets {
                if !named(&item_id, &target_ref) {
                    return Err(invalid("item_id and target_ref are required"));
                }
                match find(&tx, &item_id, target_kind, &target_ref)? {
                    None => {
                        let input = DismissInput { item_id: item_id.clone(), target_kind, target_ref };
                        insert(&tx, &new_link(parts, &input, source, state, now)?)?;
                    }
                    Some(mut there) if there.state == LinkState::Suggested && state == LinkState::Linked => {
                        (there.state, there.source, there.last_at) = (state, source, now);
                        update(&tx, &there)?;
                    }
                    Some(_) => continue,
                }
                changes.push(journal::append(&tx, &item_id, &workspace_id, change_kind::LINKED, now)?);
            }
            access.held(|| commit(tx))?;
            changes.iter().for_each(|change| parts.events.changed(change));
            Ok(made)
        })
        .await
    }
}
