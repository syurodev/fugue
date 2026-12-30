//! Loading a workspace. An edit of `fugue.toml` made outside Fugue applies at once unless it
//! changes policy; then the accepted copy keeps applying until the user confirms.

use std::os::fd::OwnedFd;

use super::{permissions, store, Record, Records, Workspace, Workspaces};
use crate::config::{self, EffectiveConfig, Layer, PolicyDiff, SessionOverride, Tier};
use crate::paths::{clean, expand_home};
use crate::root::{missing_names, resolve_root_path, validate_root};
use crate::{fsys, Error, Kind, Result, Root};

/// What a load or a change starts from.
pub(super) struct Inputs {
    pub record: Record,
    pub disk: Vec<u8>,
    pub accepted: Layer,
    pub accepted_bytes: Vec<u8>,
    pub global: Option<Layer>,
}

/// What applies, and how it relates to the file on disk.
struct Active {
    layer: Layer,
    pending: bool,
    diffs: Vec<PolicyDiff>,
    error: Option<Error>,
}

pub(super) fn save(db: &impl Records, was: &Record, now: &Record) -> Result<()> {
    let (was, now) = (was.clone(), now.clone());
    db.run(move |db| store::update(db, &was, &now))
}

fn unconfirmed() -> Error {
    Error::new(Kind::ConfigUnconfirmed, "the accepted configuration copy is missing or does not match")
}

fn plain_id(id: &str) -> Result<()> {
    let plain = !id.is_empty() && id != "." && id != ".." && !id.contains(['/', '\0']);
    plain.then_some(()).ok_or_else(|| Error::new(Kind::NotFound, "workspace not found"))
}

/// The bytes of `fugue.toml`. It was there a moment ago (`permissions::check`), so its absence means the workspace
/// cannot be read now, as while an editor saves it, and not that there is no workspace: a client forgets one that is
/// not found.
fn disk_config(dir: &std::os::fd::OwnedFd) -> Result<Vec<u8>> {
    config::read_optional(dir, "fugue.toml")?.ok_or_else(|| Error::new(Kind::OwnershipInvalid, "fugue.toml is gone"))
}

impl Workspaces {
    fn global_layer(&self) -> Result<Option<Layer>> {
        let dir: OwnedFd = match fsys::open_dir(&self.paths.fugue_home) {
            Ok(dir) => dir,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::new(Kind::ConfigInvalid, "the Fugue directory could not be opened")),
        };
        permissions::check_file(&dir, "config.toml", true)?;
        config::read_optional(&dir, "config.toml")?.map(|raw| config::decode(Tier::Global, &raw, &self.home)).transpose()
    }

    /// The defaults and `config.toml`, for when no workspace is selected.
    pub fn global_config(&self) -> Result<EffectiveConfig> {
        let base = config::default_config(&self.paths, "");
        Ok(config::merge(base, self.global_layer()?.as_ref(), None, None, &self.home))
    }

    /// The copy of the configuration the user last agreed to, in the data directory.
    fn accepted_copy(&self, id: &str, hash: &str) -> Result<(Vec<u8>, Layer)> {
        if hash.is_empty() {
            return Err(unconfirmed());
        }
        let dir = permissions::check_dir(&self.paths.accepted_dir(id)).map_err(|_| unconfirmed())?;
        permissions::check_file(&dir, "accepted.toml", true)?;
        let raw = config::read_optional(&dir, "accepted.toml")?.filter(|raw| config::hash(raw) == hash).ok_or_else(unconfirmed)?;
        let mut layer = config::decode(Tier::Workspace, &raw, &self.home)?;
        self.spell_roots(&mut layer);
        Ok((raw, layer))
    }

    /// [`save`] of a record that names a new accepted copy. When it fails the copy `before`, which
    /// the record still names, is put back: without it nothing of the workspace would read.
    pub(super) fn save_accepted(&self, db: &impl Records, was: &Record, now: &Record, before: &[u8]) -> Result<()> {
        let saved = save(db, was, now);
        // Another writer's record names its own copy.
        if saved.as_ref().is_err_and(|error| !matches!(error.kind, Kind::ConfigChanged | Kind::NotFound)) {
            // When this fails too, reads answer that the configuration is not confirmed.
            let _unrestored = self.write_accepted(&now.id, before);
        }
        saved
    }

    pub(super) fn write_accepted(&self, id: &str, content: &[u8]) -> Result<()> {
        let dir = self.paths.accepted_dir(id);
        permissions::create_dirs(&dir)?;
        permissions::check_dir(&dir)?;
        self.replace(&dir, "accepted.toml", content)
    }

    /// Writes each root path with `~` expanded and cleaned, by the text alone: a link is never
    /// followed here, so where a path leads is not taken for what the user wrote.
    pub(super) fn spell_roots(&self, layer: &mut Layer) {
        for root in layer.roots.iter_mut().flatten() {
            let expanded = expand_home(&root.path, &self.home);
            if expanded.starts_with('/') {
                root.path = clean(&expanded);
            }
        }
    }

    /// Where each root of `layer` leads now; `None` for one that cannot be resolved.
    fn leads(&self, layer: &Layer) -> Vec<Option<String>> {
        layer.roots.iter().flatten().map(|root| resolve_root_path(&root.path, &self.home, &self.paths).ok()).collect()
    }

    /// The keys `layer` changes, against the accepted one, its roots leading to `leads`. A root
    /// that leads elsewhere than it is written is a change of the roots even when the text is not.
    pub(super) fn arrow_diffs(
        &self,
        id: &str,
        global: Option<&Layer>,
        accepted: &Layer,
        layer: &Layer,
        leads: &[Option<String>],
    ) -> Vec<PolicyDiff> {
        let old = self.effective(id, global, accepted, None);
        let mut new = self.effective(id, global, layer, None);
        for (root, leads) in new.roots.iter_mut().zip(leads) {
            if let Some(leads) = leads.as_ref().filter(|leads| **leads != root.path) {
                root.path = format!("{} -> {leads}", root.path);
            }
        }
        config::diff_policy(&old, &new)
    }

    fn pending_diffs(&self, id: &str, global: Option<&Layer>, accepted: &Layer, layer: &Layer) -> Vec<PolicyDiff> {
        self.arrow_diffs(id, global, accepted, layer, &self.leads(layer))
    }

    /// Refuses a change made through Fugue while an edit waits, which the write would accept
    /// unseen. A file that was edited and cannot be read is refused with its own error. An
    /// unchanged file waits too when an accepted root has become a link.
    pub(super) fn refuse_pending(&self, inputs: &Inputs) -> Result<()> {
        let mut layer = config::decode(Tier::Workspace, &inputs.disk, &self.home)?;
        self.spell_roots(&mut layer);
        if self.pending_diffs(&inputs.record.id, inputs.global.as_ref(), &inputs.accepted, &layer).is_empty() {
            return Ok(());
        }
        Err(Error::new(Kind::ConfigUnconfirmed, "confirm or reject the pending configuration change first"))
    }

    pub(super) fn inputs(&self, db: &impl Records, id: &str) -> Result<Inputs> {
        plain_id(id)?;
        let asked = id.to_owned();
        let record = db.run(move |db| store::get(db, &asked))?;
        (self.probe)(id);
        let dir = permissions::check(&self.paths, id)?;
        let (accepted_bytes, accepted) = self.accepted_copy(id, &record.accepted_hash)?;
        let global = self.global_layer()?;
        let disk = disk_config(&dir)?;
        Ok(Inputs { record, disk, accepted, accepted_bytes, global })
    }

    pub(super) fn effective(&self, id: &str, global: Option<&Layer>, layer: &Layer, over: Option<&SessionOverride>) -> EffectiveConfig {
        config::merge(config::default_config(&self.paths, id), global, Some(layer), over, &self.home)
    }

    /// The workspace as it applies now.
    pub fn get(&self, db: &impl Records, id: &str) -> Result<Workspace> {
        self.load(db, id, None)
    }

    /// [`Workspaces::get`] with the bytes of `fugue.toml` its [`Workspace::config_hash`] is of.
    pub fn get_with_config(&self, db: &impl Records, id: &str) -> Result<(Workspace, Vec<u8>)> {
        self.load_from(db, id, None)
    }

    /// [`Workspaces::get`] with the model and effort of one session.
    pub fn load(&self, db: &impl Records, id: &str, over: Option<&SessionOverride>) -> Result<Workspace> {
        self.load_from(db, id, over).map(|(workspace, _)| workspace)
    }

    fn load_from(&self, db: &impl Records, id: &str, over: Option<&SessionOverride>) -> Result<(Workspace, Vec<u8>)> {
        if let Some(over) = over {
            let session = |key: &str, value: &str| match value.is_empty() {
                true => String::new(),
                false => format!("{key} = {}\n", toml::Value::String(value.to_owned())),
            };
            let text = session("model", &over.model) + &session("effort", &over.effort);
            config::decode(Tier::Session, text.as_bytes(), &self.home)?;
        }
        let Inputs { mut record, disk, accepted, accepted_bytes, global } = self.inputs(db, id)?;
        let hash = config::hash(&disk);
        let active = self.reconcile(db, &mut record, &disk, &hash, (accepted, &accepted_bytes), global.as_ref())?;
        let config = self.effective(id, global.as_ref(), &active.layer, over);
        Ok((self.build(db, record, hash, config, active)?, disk))
    }

    /// Compares the file on disk with what was accepted and records what it finds.
    fn reconcile(
        &self,
        db: &impl Records,
        record: &mut Record,
        disk: &[u8],
        hash: &str,
        (accepted, accepted_bytes): (Layer, &[u8]),
        global: Option<&Layer>,
    ) -> Result<Active> {
        let was = record.clone();
        // The hash the client is shown is stored, so that it can reject or replace the file.
        let seen = |record: &mut Record| match record.config_hash == hash {
            true => Ok(()),
            false => {
                record.config_hash = hash.to_owned();
                save(db, &was, record)
            }
        };
        let mut layer = match config::decode(Tier::Workspace, disk, &self.home) {
            Ok(layer) => layer,
            Err(error) => {
                seen(record)?;
                return Ok(Active { layer: accepted, pending: false, diffs: Vec::new(), error: Some(error) });
            }
        };
        self.spell_roots(&mut layer);
        // Also for the accepted file: a link may have taken the place of one of its roots.
        let diffs = self.pending_diffs(&record.id, global, &accepted, &layer);
        if !diffs.is_empty() {
            seen(record)?;
            return Ok(Active { layer: accepted, pending: true, diffs, error: None });
        }
        if hash == record.accepted_hash {
            // An edit taken back by hand, or a rejection that did not reach the record: a stale
            // hash there would refuse every change.
            seen(record)?;
            return Ok(Active { layer, pending: false, diffs: Vec::new(), error: None });
        }
        record.config_revision += 1;
        record.config_hash = hash.to_owned();
        record.accepted_hash = hash.to_owned();
        self.write_accepted(&record.id, disk)?;
        self.save_accepted(db, &was, record, accepted_bytes)?;
        Ok(Active { layer, pending: false, diffs: Vec::new(), error: None })
    }

    fn build(&self, db: &impl Records, record: Record, hash: String, config: EffectiveConfig, active: Active) -> Result<Workspace> {
        let (id, known) = (record.id.clone(), record.missing_roots.clone());
        let workspace = self.describe(record, hash, config, active);
        if workspace.missing_roots != known {
            let missing = workspace.missing_roots.clone();
            db.run(move |db| store::set_missing(db, &id, &missing))?;
        }
        Ok(workspace)
    }

    /// Tells `db` of the change it has just stored, from what is in hand: nothing here can fail.
    /// `content` is the `fugue.toml` the change left.
    pub(super) fn tell_stored(&self, db: &impl Records, record: &Record, global: Option<&Layer>, layer: Layer, content: &[u8]) {
        let config = self.effective(&record.id, global, &layer, None);
        let made = Active { layer, pending: false, diffs: Vec::new(), error: None };
        db.stored(&self.describe(record.clone(), record.config_hash.clone(), config, made), content);
    }

    fn describe(&self, record: Record, hash: String, config: EffectiveConfig, active: Active) -> Workspace {
        let mut roots = config.roots.clone();
        let mut valid: Vec<Root> = Vec::with_capacity(roots.len());
        let mut invalid = std::collections::BTreeMap::new();
        for root in &mut roots {
            match validate_root(root, &self.home, &self.paths, &valid) {
                Ok(canonical) if canonical.path == root.path => valid.push(canonical),
                // What was accepted is the path, not wherever a link now points it.
                Ok(_) => drop(invalid.insert(root.name.clone(), Error::new(Kind::RootInvalid, "the root path now leads elsewhere"))),
                Err(err) if err.kind == Kind::RootMissing => valid.push(root.clone()),
                Err(err) => drop(invalid.insert(root.name.clone(), err)),
            }
        }
        Workspace {
            name: config.name.clone(),
            dir: self.paths.workspace_dir(&record.id),
            id: record.id,
            roots,
            config,
            config_revision: record.config_revision,
            policy_revision: record.policy_revision,
            config_hash: hash,
            accepted_config_hash: record.accepted_hash,
            missing_roots: missing_names(&valid),
            invalid_roots: invalid,
            pending_confirmation: active.pending,
            policy_diff: active.diffs,
            config_error: active.error,
            created_at: record.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_configuration_that_vanished_is_not_a_workspace_that_does_not_exist() {
        let dir = crate::tests::TempDir::new();
        let open = crate::fsys::open_dir(&dir.0).unwrap();
        assert_eq!(disk_config(&open).unwrap_err().kind, Kind::OwnershipInvalid);
    }
}
