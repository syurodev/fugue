//! Adding, changing and removing roots through the versioned write path.

use fugue_storage::rusqlite::Connection;

use super::update::{check_expected, refuse_followed};
use super::{Workspace, Workspaces};
use crate::config::{self, Tier};
use crate::root::validate_root;
use crate::{Error, Kind, Result, Root, RootSpec};

fn unknown() -> Error {
    Error::new(Kind::RootInvalid, "root was not found")
}

impl Workspaces {
    pub fn add_root(&self, db: &Connection, id: &str, expected_hash: &str, spec: &RootSpec) -> Result<Workspace> {
        self.change_roots(db, id, expected_hash, |mut roots| {
            let root = validate_root(spec, &self.home, &self.paths, &roots)?;
            roots.push(root);
            Ok(roots)
        })
    }

    pub fn remove_root(&self, db: &Connection, id: &str, expected_hash: &str, name: &str) -> Result<Workspace> {
        self.change_roots(db, id, expected_hash, |mut roots| {
            let at = roots.iter().position(|root| root.name == name).ok_or_else(unknown)?;
            roots.remove(at);
            Ok(roots)
        })
    }

    /// Changes the root `name`; an empty field of `update` stays as it is.
    pub fn update_root(&self, db: &Connection, id: &str, expected_hash: &str, name: &str, update: &RootSpec) -> Result<Workspace> {
        self.change_roots(db, id, expected_hash, |mut roots| {
            let at = roots.iter().position(|root| root.name == name).ok_or_else(unknown)?;
            let current = roots.remove(at);
            let or = |new: &str, old: String| if new.is_empty() { old } else { new.to_owned() };
            let spec = Root {
                name: or(&update.name, current.name),
                path: or(&update.path, current.path),
                access: or(&update.access, current.access),
            };
            let changed = validate_root(&spec, &self.home, &self.paths, &roots)?;
            roots.insert(at, changed);
            Ok(roots)
        })
    }

    fn change_roots(
        &self,
        db: &Connection,
        id: &str,
        expected_hash: &str,
        change: impl FnOnce(Vec<Root>) -> Result<Vec<Root>>,
    ) -> Result<Workspace> {
        let inputs = self.inputs(db, id)?;
        check_expected(&inputs.disk, &inputs.record.config_hash, expected_hash)?;
        self.refuse_pending(&inputs)?;
        let mut layer = config::decode(Tier::Workspace, &inputs.disk, &self.home)?;
        self.spell_roots(&mut layer);
        let written = layer.roots.as_deref().unwrap_or_default();
        let roots = self.validate_all(written)?;
        refuse_followed(&inputs.accepted, written, &roots)?;
        let content = config::rewrite_roots(&inputs.disk, &change(roots)?)?;
        self.update_config(db, id, &content, expected_hash)
    }
}
