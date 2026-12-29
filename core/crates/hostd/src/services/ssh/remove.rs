//! `Delete` of `delete.go` and `Duplicate` of `duplicate.go`.

use std::sync::Arc;
use std::time::UNIX_EPOCH;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite::Connection;
use fugue_storage::{db_error, erase_log};
use fugue_vault::{Snapshot, Vault};

use super::model::{invalid, validate_name, Config, MAX_CONFIGS};
use super::save::{name_taken, outdated};
use super::store::{self, visible_in, Body};
use super::SshConfigs;

/// Something that uses a configuration.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct User {
    pub(crate) kind: &'static str,
    pub(crate) id: String,
    pub(crate) name: String,
}

#[derive(Debug, Default)]
pub(crate) struct Deleted {
    pub(crate) deleted: bool,
    /// The users the caller may see.
    pub(crate) users: Vec<User>,
    /// Users in other workspaces; they are never named but still ask for `confirm`.
    pub(crate) hidden: u32,
}

struct Removal {
    id: String,
    workspace_id: String,
    confirm: bool,
    now: std::time::Duration,
}

/// A configuration whose secret does not follow the jump it lost.
struct Outdated {
    id: String,
    workspace_id: String,
    /// Its stored record, when it has one.
    secret_ref: String,
}

/// What a delete leaves to do after its commit.
struct Removed {
    out: Deleted,
    /// The stored record of the removed row.
    secret_ref: String,
    outdated: Vec<Outdated>,
}

/// The database part of a delete. A confirmed one clears the jump of every configuration that
/// named this one, in any scope, so none is left pointing at nothing.
fn remove(conn: &mut Connection, vault: &Vault, epoch: &Snapshot, asked: &Removal) -> Result<Removed, Error> {
    let tx = conn.transaction().map_err(|e| db_error("begin delete ssh configuration", e))?;
    let (_, body) = store::load_visible(&tx, &asked.id, &asked.workspace_id)?.open(vault)?;
    let referrers = store::referrers(&tx, &asked.id)?;
    let mut out = Deleted::default();
    for row in &referrers {
        if visible_in(&row.scope_kind, &row.scope_id, &asked.workspace_id) {
            out.users.push(User { kind: "ssh_config", id: row.id.clone(), name: row.name.clone() });
        } else {
            out.hidden += 1;
        }
    }
    let (databases, hidden) = store::database_users(&tx, &asked.id, &asked.workspace_id)?;
    out.users.extend(databases.into_iter().map(|(id, name)| User { kind: "database_connection", id, name }));
    out.hidden += hidden;
    if (!out.users.is_empty() || out.hidden > 0) && !asked.confirm {
        return Ok(Removed { out, secret_ref: String::new(), outdated: Vec::new() });
    }
    let mut dropped = Vec::new();
    // Each is sealed again, so that the sealed copy of the reference stays equal to the column.
    for row in &referrers {
        let (mut config, mut body) = row.open(vault)?;
        (config.proxy_jump_id, config.updated_at) = (String::new(), asked.now);
        // As on a `Save` that changes the jump.
        if outdated(&body, &config) {
            let secret_ref = std::mem::take(&mut body.secret_ref);
            dropped.push(Outdated { id: config.id.clone(), workspace_id: config.scope.workspace_id.clone(), secret_ref });
        }
        store::update(&tx, vault, &config, &body)?;
    }
    tx.execute("DELETE FROM ssh_configs WHERE config_id = ?", [&asked.id]).map_err(|e| db_error("delete ssh configuration", e))?;
    vault.with_unlocked(epoch, || tx.commit().map_err(|e| db_error("commit delete ssh configuration", e)))?;
    // What was removed leaves the log too, now or at a later call.
    let _owed = erase_log(conn);
    out.deleted = true;
    Ok(Removed { out, secret_ref: body.secret_ref, outdated: dropped })
}

/// The requested name, or the first free "name (copy)", "name (copy 2)" and so on, cut to fit
/// the limit of a name.
fn copy_name(conn: &Connection, source: &Config, requested: String) -> Result<String, Error> {
    if !requested.is_empty() {
        if store::name_taken(conn, &source.scope, &requested, "")? {
            return Err(name_taken());
        }
        return Ok(requested);
    }
    for n in 1..=MAX_CONFIGS + 1 {
        let suffix = if n == 1 { " (copy)".to_owned() } else { format!(" (copy {n})") };
        let mut name: String = source.name.chars().take(100 - suffix.len()).collect();
        name.push_str(&suffix);
        if !store::name_taken(conn, &source.scope, &name, "")? {
            return Ok(name);
        }
    }
    Err(Error::new(Code::SSHNameTaken, "no free copy name"))
}

impl SshConfigs {
    /// Removes a configuration. When it has users and `confirm` is false it is kept.
    pub(crate) async fn delete(self: &Arc<Self>, id: String, workspace_id: String, confirm: bool) -> Result<Deleted, Error> {
        let epoch = self.unlocked()?;
        let this = Arc::clone(self);
        super::finish(async move {
            let _one = this.writes.lock().await;
            let now = this.clock.now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let announced = workspace_id.clone();
            let asked = Removal { id, workspace_id, confirm, now };
            let vault = this.vault.clone();
            let (removed, id) = this.store.call(move |conn| Ok((remove(conn, &vault, &epoch, &asked)?, asked.id))).await?;
            let Removed { out, secret_ref, outdated } = removed;
            if out.deleted {
                // Its own client and those that went through it must not outlive it.
                this.tunnels.stop_using(&id);
                this.tests.stop_using(&id);
                this.held.drop_all(&id);
                if !secret_ref.is_empty() {
                    this.delete_secret(&secret_ref).await;
                }
                this.publish("config_deleted", &id, &announced);
                for referrer in outdated {
                    this.held.drop_all(&referrer.id);
                    if !referrer.secret_ref.is_empty() {
                        this.delete_secret(&referrer.secret_ref).await;
                    }
                    this.publish("config_saved", &referrer.id, &referrer.workspace_id);
                }
            }
            Ok(out)
        })
        .await
    }

    /// Copies a configuration under a new id. The copy has no secret and no trusted host key:
    /// neither follows a copy.
    pub(crate) async fn duplicate(self: &Arc<Self>, id: String, workspace_id: String, name: String) -> Result<Config, Error> {
        let epoch = self.unlocked()?;
        if !name.is_empty() {
            validate_name(&name)?;
        }
        let this = Arc::clone(self);
        super::finish(async move {
            let _one = this.writes.lock().await;
            let now = this.clock.now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let (vault, ids) = (this.vault.clone(), Arc::clone(&this.ids));
            let copy = this
                .store
                .call(move |conn| {
                    let tx = conn.transaction().map_err(|e| db_error("begin duplicate ssh configuration", e))?;
                    let (mut config, _) = store::load_visible(&tx, &id, &workspace_id)?.open(&vault)?;
                    config.trusted_host_keys.clear();
                    config.name = copy_name(&tx, &config, name)?;
                    if store::count_in_scope(&tx, &config.scope)? >= MAX_CONFIGS {
                        return Err(invalid("the scope already holds the maximum number of configurations"));
                    }
                    config.id = ids.new_id().map_err(|e| Error::wrap(Code::Internal, "generate ssh configuration id", e))?;
                    (config.created_at, config.updated_at) = (now, now);
                    store::insert(&tx, &vault, &config, &Body::of(&config))?;
                    vault.with_unlocked(&epoch, || tx.commit().map_err(|e| db_error("commit duplicate ssh configuration", e)))?;
                    Ok(config)
                })
                .await?;
            this.publish("config_duplicated", &copy.id, &copy.scope.workspace_id);
            Ok(copy)
        })
        .await
    }
}
