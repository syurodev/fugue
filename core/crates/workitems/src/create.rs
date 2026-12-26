//! New items: a local one with the next key of its workspace, and the Jira one of a site and key.

use std::time::SystemTime;

use fugue_storage::db_error;
use fugue_storage::rusqlite::{params, OptionalExtension, Transaction};

use crate::detect::is_bare_host;
use crate::error::{conflict, internal, invalid, Failure};
use crate::input::CreateLocalInput;
use crate::journal::{self, change_kind, Change};
use crate::keys::{default_key_prefix, validate_jira_key, validate_key_prefix};
use crate::read::{load_item, unsigned};
use crate::records::WorkItem;
use crate::seal::{self, Access};
use crate::store::{commit, Parts, WorkItems};
use crate::time::millis;
use crate::types::{Kind, StatusCategory, MAX_ID_BYTES, MAX_SITE_BYTES, MAX_TITLE_CHARS};

/// Refuses a workspace id that names nothing or is longer than any id.
pub(crate) fn check_workspace_id(workspace_id: &str) -> Result<(), Failure> {
    match workspace_id.trim().is_empty() || workspace_id.len() > MAX_ID_BYTES {
        true => Err(invalid("workspace_id is required")),
        false => Ok(()),
    }
}

/// The next key of the workspace's board, which is made with the first key.
fn allocate_key(tx: &Transaction<'_>, input: &CreateLocalInput) -> Result<String, Failure> {
    let board = tx
        .query_row("SELECT key_prefix, next_number, revision FROM work_item_boards WHERE workspace_id = ?1", [&input.workspace_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, unsigned(row, 2)?))
        })
        .optional()?;
    let configured = input.key_prefix_override.as_str();
    let Some((current, number, revision)) = board else {
        let prefix = match configured.is_empty() {
            true => default_key_prefix(&input.workspace_name),
            false => configured.to_owned(),
        };
        tx.execute(
            "INSERT INTO work_item_boards (workspace_id, key_prefix, next_number, revision) VALUES (?1, ?2, 2, 1)",
            params![input.workspace_id, prefix],
        )?;
        return Ok(format!("{prefix}-1"));
    };
    let prefix = if configured.is_empty() { current } else { configured.to_owned() };
    let next = number.checked_add(1).ok_or_else(|| internal("the work item board ran out of numbers"))?;
    let next_revision = revision.checked_add(1).and_then(|next| i64::try_from(next).ok());
    let next_revision = next_revision.ok_or_else(|| internal("the work item board ran out of revisions"))?;
    let changed = tx.execute(
        "UPDATE work_item_boards SET key_prefix = ?1, next_number = ?2, revision = ?3 WHERE workspace_id = ?4 AND revision = ?5",
        params![prefix, next, next_revision, input.workspace_id, next_revision - 1],
    )?;
    match changed {
        0 => Err(conflict("board", revision)),
        _ => Ok(format!("{prefix}-{number}")),
    }
}

impl WorkItems {
    /// A local item with the next key of its workspace, in one transaction.
    pub async fn create_local_item(&self, input: CreateLocalInput) -> Result<WorkItem, Failure> {
        check_workspace_id(&input.workspace_id)?;
        let title = input.title.trim().to_owned();
        if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
            return Err(invalid("title must be between 1 and 500 characters"));
        }
        if !input.key_prefix_override.is_empty() {
            validate_key_prefix(&input.key_prefix_override)?;
        }
        let status = input.status_category.unwrap_or(StatusCategory::Todo);
        self.db(move |parts, conn| {
            let access = Access::new(parts);
            access.require_unlocked()?;
            let item_id = parts.new_id("generate work item id")?;
            let sealed = access.seal(seal::item(&item_id), &title)?;
            let now = parts.clock.now();
            let tx = conn.transaction().map_err(|err| db_error("begin create local item", err))?;
            let board_key = allocate_key(&tx, &input)?;
            tx.execute(
                "INSERT INTO work_items (item_id, kind, external_key, external_site, board_key, workspace_id,
                     status_category, archived_at, revision, created_at, updated_at, sealed)
                 VALUES (?1, 'local', '', '', ?2, ?3, ?4, NULL, 1, ?5, ?5, ?6)",
                params![item_id, board_key, input.workspace_id, status.as_str(), millis(now), sealed],
            )?;
            let change = journal::append(&tx, &item_id, &input.workspace_id, change_kind::CREATED, now)?;
            access.held(|| commit(tx))?;
            parts.events.changed(&change);
            Ok(WorkItem {
                item_id,
                kind: Kind::Local,
                external_key: String::new(),
                external_site: String::new(),
                board_key,
                workspace_id: input.workspace_id,
                status_category: status,
                archived_at: None,
                revision: 1,
                created_at: now,
                updated_at: now,
                vault_locked: false,
                title,
                roots: Vec::new(),
                snapshot: None,
                links: Vec::new(),
                steps: Vec::new(),
                note: None,
            })
        })
        .await
    }

    /// The item of a Jira issue, made with its metadata only when there is none. The second value
    /// says whether it was made. It works while the vault is locked.
    pub async fn get_or_create_jira_item(&self, workspace_id: &str, site: &str, key: &str) -> Result<(WorkItem, bool), Failure> {
        let issue = Issue::checked(workspace_id, site, key)?;
        self.db(move |parts, conn| {
            let access = Access::new(parts);
            let tx = conn.transaction().map_err(|err| db_error("begin get or create jira item", err))?;
            if let Some(item_id) = issue.find(&tx)? {
                let item = load_item(&tx, &access, &item_id)?;
                access.held(|| commit(tx))?;
                return Ok((item, false));
            }
            let (item_id, change) = issue.insert(parts, &tx, parts.clock.now())?;
            let item = load_item(&tx, &access, &item_id)?;
            access.held(|| commit(tx))?;
            parts.events.changed(&change);
            Ok((item, true))
        })
        .await
    }
}

/// A Jira issue a workspace may get an item of.
pub(crate) struct Issue {
    workspace_id: String,
    site: String,
    key: String,
}

impl Issue {
    pub(crate) fn checked(workspace_id: &str, site: &str, key: &str) -> Result<Self, Failure> {
        check_workspace_id(workspace_id)?;
        let site = site.trim().chars().map(crate::detect::lower).collect::<String>();
        if site.len() > MAX_SITE_BYTES || !is_bare_host(&site) {
            return Err(invalid("site must be a bare host"));
        }
        validate_jira_key(key)?;
        Ok(Self { workspace_id: workspace_id.to_owned(), site, key: key.to_owned() })
    }

    /// The item of the issue, if there is one.
    pub(crate) fn find(&self, tx: &Transaction<'_>) -> Result<Option<String>, Failure> {
        let sql = "SELECT item_id FROM work_items WHERE kind = 'jira' AND external_site = ?1 AND external_key = ?2";
        Ok(tx.query_row(sql, params![self.site, self.key], |row| row.get(0)).optional()?)
    }

    /// The new item, and the news of it for after the commit.
    pub(crate) fn insert(&self, parts: &Parts, tx: &Transaction<'_>, now: SystemTime) -> Result<(String, Change), Failure> {
        let item_id = parts.new_id("generate jira work item id")?;
        tx.execute(
            "INSERT INTO work_items (item_id, kind, external_key, external_site, board_key, workspace_id,
                 status_category, archived_at, revision, created_at, updated_at, sealed)
             VALUES (?1, 'jira', ?2, ?3, '', ?4, 'todo', NULL, 1, ?5, ?5, x'')",
            params![item_id, self.key, self.site, self.workspace_id, millis(now)],
        )?;
        let change = journal::append(tx, &item_id, &self.workspace_id, change_kind::CREATED, now)?;
        Ok((item_id, change))
    }
}
