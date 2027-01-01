//! Purpose: delete and duplicate, Go's `Delete` and `duplicate.go`.
//! Owner: Database module (FUG-672).
//! Callers: the database service of `fugue-hostd`.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite::Connection as Sqlite;
use fugue_storage::{db_error, erase_log};
use fugue_vault::State;

use crate::model::{Connection, MAX_CONNECTIONS, MAX_NAME_CHARS};
use crate::records::{self, commit_under, Body};
use crate::save::{name_taken, prepare_new};
use crate::service::{locked, Database};
use crate::validate::validate_name;

impl Database {
    /// Removes a connection, its history and its secrets.
    pub async fn delete(self: &Arc<Self>, id: String, workspace_id: String) -> Result<(), Error> {
        let this = Arc::clone(self);
        self.write(async move {
            let epoch = this.require_unlocked()?;
            let _one = this.writes.lock().await;
            let (vault, row, workspace) = (this.parts.vault.clone(), id.clone(), workspace_id.clone());
            // `None` when the record does not open: it is damaged.
            let body = this
                .db(move |conn| match records::load_visible(conn, &row, &workspace)?.open(&vault) {
                    Ok((_, body)) => Ok(Some(body)),
                    Err(_) if vault.snapshot().state == State::Unlocked => Ok(None),
                    Err(_) => Err(locked()),
                })
                .await?;
            let (vault, row) = (this.parts.vault.clone(), id.clone());
            this.db(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin delete database connection", e))?;
                let deleted = tx.execute("DELETE FROM database_connections WHERE connection_id = ?1", [row]);
                deleted.map_err(|e| db_error("delete database connection", e))?;
                commit_under(tx, &vault, &epoch, "commit delete database connection")?;
                // What was removed leaves the log too, now or at a later call.
                let _owed = erase_log(conn);
                Ok(())
            })
            .await?;
            this.memory.forget_connection(&id);
            this.sessions.close_conn(&id);
            this.running_tests.cancel_conn(&id);
            this.catalog.invalidate(&id, "", "", true);
            this.pools.close_conn(&id).await;
            match body {
                Some(body) => {
                    this.delete_secret(&body.password_ref).await;
                    this.delete_secret(&body.key_password_ref).await;
                    Ok(())
                }
                // What it named cannot be read: the secrets no connection names go.
                None => this.sweep().await,
            }
        })
        .await
    }

    /// Copies a connection under a new id, without its password and key password: neither
    /// follows a copy. An empty name gives a free `<name> (copy)`.
    pub async fn duplicate(self: &Arc<Self>, id: String, workspace_id: String, name: String) -> Result<Connection, Error> {
        let this = Arc::clone(self);
        self.write(async move {
            let epoch = this.require_unlocked()?;
            if !name.is_empty() {
                validate_name(&name)?;
            }
            let _one = this.writes.lock().await;
            let db = Arc::clone(&this);
            this.db(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin duplicate database connection", e))?;
                let (mut c, _) = records::load_visible(&tx, &id, &workspace_id)?.open(&db.parts.vault)?;
                c.settings.name = copy_name(&tx, &c, &name)?;
                prepare_new(&tx, db.parts.ids.as_ref(), db.parts.clock.as_ref(), &mut c)?;
                records::insert(&tx, &db.parts.vault, &c, &Body::of(&c, String::new(), String::new()))?;
                commit_under(tx, &db.parts.vault, &epoch, "commit duplicate database connection")?;
                Ok(c)
            })
            .await
        })
        .await
    }
}

/// The requested name, or the first free `<name> (copy)`, `<name> (copy 2)` and so on, cut to fit
/// the name limit.
fn copy_name(conn: &Sqlite, source: &Connection, requested: &str) -> Result<String, Error> {
    if !requested.is_empty() {
        if records::name_taken(conn, &source.scope, requested, "")? {
            return Err(name_taken());
        }
        return Ok(requested.to_owned());
    }
    for n in 1..=MAX_CONNECTIONS + 1 {
        let suffix = if n == 1 { " (copy)".to_owned() } else { format!(" (copy {n})") };
        let stem: String = source.settings.name.chars().take(MAX_NAME_CHARS - suffix.len()).collect();
        let candidate = stem + &suffix;
        if !records::name_taken(conn, &source.scope, &candidate, "")? {
            return Ok(candidate);
        }
    }
    Err(Error::new(Code::DatabaseNameTaken, "no free copy name"))
}
