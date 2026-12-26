//! Changes of `fugue.toml` made through Fugue. Each names the version it was made against; the
//! accepted copy is written before the record.

use super::load::{save, Inputs};
use super::{Records, Workspace, Workspaces};
use crate::config::{self, Layer, Patch, PolicyDiff, Tier};
use crate::workspacemd::workspace_md;
use crate::{Error, Kind, Result, Root};

pub(super) fn check_expected(disk: &[u8], stored: &str, expected: &str) -> Result<()> {
    let same = !expected.is_empty() && config::hash(disk) == expected && stored == expected;
    same.then_some(()).ok_or_else(|| Error::new(Kind::ConfigChanged, "workspace configuration hash does not match expected_hash"))
}

/// Refuses to write where an accepted root now leads: only a confirmation accepts that.
pub(super) fn refuse_followed(accepted: &Layer, written: &[Root], resolved: &[Root]) -> Result<()> {
    let accepted = accepted.roots.as_deref().unwrap_or_default();
    let followed = written
        .iter()
        .zip(resolved)
        .any(|(written, resolved)| written.path != resolved.path && accepted.iter().any(|root| root.path == written.path));
    if followed {
        return Err(Error::new(Kind::ConfigUnconfirmed, "an accepted root became a link; confirm the change first"));
    }
    Ok(())
}

impl Workspaces {
    /// Replaces the configuration by `content`.
    pub fn update_config(&self, db: &impl Records, id: &str, content: &[u8], expected_hash: &str) -> Result<Workspace> {
        let inputs = self.inputs(db, id)?;
        check_expected(&inputs.disk, &inputs.record.config_hash, expected_hash)?;
        self.commit(db, inputs, content, true, None)
    }

    /// Sets single fields, keeping the comments and the order of the file.
    pub fn patch_config(&self, db: &impl Records, id: &str, expected_hash: &str, patches: &[Patch]) -> Result<Workspace> {
        let inputs = self.inputs(db, id)?;
        check_expected(&inputs.disk, &inputs.record.config_hash, expected_hash)?;
        self.refuse_pending(&inputs)?;
        let content = config::patch_toml(&inputs.disk, patches)?;
        self.commit(db, inputs, &content, true, None)
    }

    /// Accepts the edit made outside Fugue that waits for the user. `shown` is the
    /// [`Workspace::policy_diff`] the user agreed to: when a link has been retargeted since, the
    /// changes are no longer those, and nothing is accepted.
    pub fn confirm_config(&self, db: &impl Records, id: &str, expected_hash: &str, shown: &[PolicyDiff]) -> Result<Workspace> {
        let inputs = self.inputs(db, id)?;
        check_expected(&inputs.disk, &inputs.record.config_hash, expected_hash)?;
        let mut layer = config::decode(Tier::Workspace, &inputs.disk, &self.home)?;
        self.spell_roots(&mut layer);
        // Resolved once: what is compared is what is written.
        let roots = self.validate_all(layer.roots.as_deref().unwrap_or_default())?;
        let leads: Vec<_> = roots.iter().map(|root| Some(root.path.clone())).collect();
        if self.arrow_diffs(id, inputs.global.as_ref(), &inputs.accepted, &layer, &leads) != shown {
            return Err(Error::new(Kind::ConfigUnconfirmed, "the changes are not those that were shown"));
        }
        let content = inputs.disk.clone();
        self.commit(db, inputs, &content, false, Some(roots))
    }

    /// Puts the accepted copy back. The policy does not change.
    pub fn reject_config(&self, db: &impl Records, id: &str, expected_hash: &str) -> Result<Workspace> {
        let Inputs { mut record, disk, accepted, accepted_bytes, global } = self.inputs(db, id)?;
        check_expected(&disk, &record.config_hash, expected_hash)?;
        self.replace(&self.paths.workspace_dir(id), "fugue.toml", &accepted_bytes)?;
        let was = record.clone();
        record.config_hash = record.accepted_hash.clone();
        save(db, &was, &record)?;
        self.tell_stored(db, &record, global.as_ref(), accepted, &accepted_bytes);
        self.get(db, id)
    }

    /// Checks `content`, writes it if it is not on disk yet, and records it as accepted.
    fn commit(&self, db: &impl Records, inputs: Inputs, content: &[u8], write: bool, checked: Option<Vec<Root>>) -> Result<Workspace> {
        let Inputs { mut record, accepted, accepted_bytes, global, .. } = inputs;
        let mut layer: Layer = config::decode(Tier::Workspace, content, &self.home)?;
        self.spell_roots(&mut layer);
        let roots = match checked {
            Some(roots) => roots,
            None => {
                let written = layer.roots.as_deref().unwrap_or_default();
                let roots = self.validate_all(written)?;
                refuse_followed(&accepted, written, &roots)?;
                roots
            }
        };
        // Where a link leads is written, so that what is accepted does not move with the link.
        let rewritten = match layer.roots.as_deref() {
            Some(written) if written != roots => Some(config::rewrite_roots(content, &roots)?),
            _ => None,
        };
        let write = write || rewritten.is_some();
        let content = rewritten.as_deref().unwrap_or(content);
        layer.roots = Some(roots.clone());
        let old = self.effective(&record.id, global.as_ref(), &accepted, None);
        let new = self.effective(&record.id, global.as_ref(), &layer, None);
        let widened = !config::diff_policy(&old, &new).is_empty();
        let dir = self.paths.workspace_dir(&record.id);
        if write {
            self.replace(&dir, "fugue.toml", content)?;
        }
        self.write_accepted(&record.id, content)?;
        let hash = config::hash(content);
        let was = record.clone();
        record.config_revision += 1;
        record.config_hash = hash.clone();
        record.accepted_hash = hash;
        record.policy_revision += i64::from(widened);
        self.save_accepted(db, &was, &record, &accepted_bytes)?;
        // Before anything else is read or can fail: the new policy is stored, so old grants must end.
        if widened {
            (self.policy_changed)(&record.id);
        }
        self.tell_stored(db, &record, global.as_ref(), layer, content);
        self.replace(&dir, "WORKSPACE.md", workspace_md(&record.id, &new.name, &roots).as_bytes())?;
        self.get(db, &record.id)
    }
}

impl Workspaces {
    /// `ask`, `allow` or `deny`: whether language servers may run.
    pub fn language_consent(&self, db: &impl Records, id: &str) -> Result<String> {
        Ok(self.get(db, id)?.config.policy.language_servers)
    }

    /// Records the user's choice. Refused while an edit waits, which the write would accept
    /// unseen.
    pub fn set_language_consent(&self, db: &impl Records, id: &str, allowed: bool) -> Result<()> {
        let workspace = self.get(db, id)?;
        if workspace.pending_confirmation {
            return Err(Error::new(Kind::ConfigUnconfirmed, "confirm or reject the pending configuration change first"));
        }
        let value = if allowed { "allow" } else { "deny" };
        let patch = Patch { key: "policy.language_servers".to_owned(), value: Some(crate::config::PatchValue::String(value.to_owned())) };
        self.patch_config(db, id, &workspace.config_hash, &[patch]).map(drop)
    }
}
