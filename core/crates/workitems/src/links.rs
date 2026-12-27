//! Soft links. A dismissed link comes back only when the user links it; no other source may.

use std::time::SystemTime;

use fugue_storage::db_error;
use fugue_storage::rusqlite::{self, params, OptionalExtension, Transaction};

use crate::error::{invalid, Failure};
use crate::input::{DismissInput, LinkInput};
use crate::journal::{self, change_kind, Change};
use crate::read::{item_head, link_row, LINK_COLUMNS};
use crate::records::Link;
use crate::store::{commit, Parts, WorkItems};
use crate::time::millis;
use crate::types::{LinkSource, LinkState, LinkTargetKind, MAX_ID_BYTES, MAX_TARGET_REF_BYTES};

pub(crate) fn named(item_id: &str, target_ref: &str) -> bool {
    !item_id.trim().is_empty() && !target_ref.trim().is_empty() && item_id.len() <= MAX_ID_BYTES && target_ref.len() <= MAX_TARGET_REF_BYTES
}

pub(crate) fn find(tx: &Transaction<'_>, item_id: &str, kind: LinkTargetKind, target_ref: &str) -> Result<Option<Link>, Failure> {
    let sql = format!("SELECT {LINK_COLUMNS} FROM work_item_links WHERE item_id = ?1 AND target_kind = ?2 AND target_ref = ?3");
    Ok(tx.query_row(&sql, params![item_id, kind.as_str(), target_ref], link_row).optional()?)
}

pub(crate) fn insert(tx: &Transaction<'_>, link: &Link) -> Result<(), Failure> {
    tx.execute(
        "INSERT INTO work_item_links (link_id, item_id, target_kind, target_ref, source, state, first_at, last_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            link.link_id,
            link.item_id,
            link.target_kind.as_str(),
            link.target_ref,
            link.source.as_str(),
            link.state.as_str(),
            millis(link.first_at),
            millis(link.last_at),
        ],
    )?;
    Ok(())
}

pub(crate) fn update(tx: &Transaction<'_>, link: &Link) -> Result<(), Failure> {
    tx.execute(
        "UPDATE work_item_links SET source = ?1, state = ?2, last_at = ?3 WHERE link_id = ?4",
        params![link.source.as_str(), link.state.as_str(), millis(link.last_at), link.link_id],
    )?;
    Ok(())
}

/// Commits, with the news when there is a change to tell.
fn finish(parts: &Parts, tx: Transaction<'_>, change: Option<Change>) -> Result<(), Failure> {
    commit(tx)?;
    if let Some(change) = change {
        parts.events.changed(&change);
    }
    Ok(())
}

pub(crate) fn new_link(
    parts: &Parts,
    input: &DismissInput,
    source: LinkSource,
    state: LinkState,
    now: SystemTime,
) -> Result<Link, Failure> {
    Ok(Link {
        link_id: parts.new_id("generate link id")?,
        item_id: input.item_id.clone(),
        target_kind: input.target_kind,
        target_ref: input.target_ref.clone(),
        source,
        state,
        first_at: now,
        last_at: now,
    })
}

impl WorkItems {
    /// Makes a link or refreshes it. It works while the vault is locked.
    pub async fn link_item(&self, input: LinkInput) -> Result<Link, Failure> {
        if !named(&input.item_id, &input.target_ref) {
            return Err(invalid("item_id and target_ref are required"));
        }
        if input.state == LinkState::Dismissed {
            return Err(invalid("link state must be linked or suggested"));
        }
        self.db(move |parts, conn| {
            let tx = conn.transaction().map_err(|err| db_error("begin link item", err))?;
            let (workspace_id, _) = item_head(&tx, &input.item_id)?;
            let now = parts.clock.now();
            let LinkInput { item_id, target_kind, target_ref, source, state } = input;
            let Some(mut link) = find(&tx, &item_id, target_kind, &target_ref)? else {
                let link = new_link(parts, &DismissInput { item_id, target_kind, target_ref }, source, state, now)?;
                insert(&tx, &link)?;
                let change = journal::append(&tx, &link.item_id, &workspace_id, change_kind::LINKED, now)?;
                finish(parts, tx, Some(change))?;
                return Ok(link);
            };
            if link.state == LinkState::Dismissed && source != LinkSource::Manual {
                finish(parts, tx, None)?;
                return Ok(link);
            }
            let before = (link.state, link.source);
            // The user's word stands; anything else may only confirm a suggestion.
            if source == LinkSource::Manual || (link.state == LinkState::Suggested && state == LinkState::Linked) {
                (link.state, link.source) = (state, source);
            }
            link.last_at = now;
            update(&tx, &link)?;
            let change = match before == (link.state, link.source) {
                true => None,
                false => Some(journal::append(&tx, &item_id, &workspace_id, change_kind::LINKED, now)?),
            };
            finish(parts, tx, change)?;
            Ok(link)
        })
        .await
    }

    /// The items linked to one target, whatever the state of each link: at most `limit`, the
    /// oldest first. For a caller that bounds how many links one source may make.
    pub async fn linked_items(&self, kind: LinkTargetKind, target_ref: &str, limit: usize) -> Result<Vec<(String, LinkState)>, Failure> {
        let target_ref = target_ref.to_owned();
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.db(move |_, conn| {
            let mut statement = conn.prepare(
                "SELECT item_id, state FROM work_item_links WHERE target_kind = ?1 AND target_ref = ?2
                 ORDER BY first_at ASC, link_id ASC LIMIT ?3",
            )?;
            let rows = statement.query_map(params![kind.as_str(), target_ref, limit], |row| {
                let state: String = row.get(1)?;
                // A word this build does not know is a link all the same.
                Ok((row.get(0)?, LinkState::parse(&state).unwrap_or(LinkState::Dismissed)))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    /// The state of the link of one item to one target, if there is one.
    pub async fn link_state(&self, item_id: &str, kind: LinkTargetKind, target_ref: &str) -> Result<Option<LinkState>, Failure> {
        let (item_id, target_ref) = (item_id.to_owned(), target_ref.to_owned());
        self.db(move |_, conn| {
            let sql = "SELECT state FROM work_item_links WHERE item_id = ?1 AND target_kind = ?2 AND target_ref = ?3";
            let state: Option<String> = conn.query_row(sql, params![item_id, kind.as_str(), target_ref], |row| row.get(0)).optional()?;
            Ok(state.map(|state| LinkState::parse(&state).unwrap_or(LinkState::Dismissed)))
        })
        .await
    }

    /// Dismisses a link, or records the dismissal of one that was not there.
    pub async fn dismiss_link(&self, input: DismissInput) -> Result<Link, Failure> {
        if !named(&input.item_id, &input.target_ref) {
            return Err(invalid("item_id, target_kind, and target_ref are required"));
        }
        self.db(move |parts, conn| {
            let tx = conn.transaction().map_err(|err| db_error("begin dismiss link", err))?;
            let (workspace_id, _) = item_head(&tx, &input.item_id)?;
            let now = parts.clock.now();
            let link = match find(&tx, &input.item_id, input.target_kind, &input.target_ref)? {
                Some(mut link) => {
                    (link.source, link.state, link.last_at) = (LinkSource::Manual, LinkState::Dismissed, now);
                    update(&tx, &link)?;
                    link
                }
                None => {
                    let link = new_link(parts, &input, LinkSource::Manual, LinkState::Dismissed, now)?;
                    insert(&tx, &link)?;
                    link
                }
            };
            let change = journal::append(&tx, &input.item_id, &workspace_id, change_kind::LINK_DISMISSED, now)?;
            finish(parts, tx, Some(change))?;
            Ok(link)
        })
        .await
    }
}
