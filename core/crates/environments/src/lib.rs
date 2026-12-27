//! Purpose: the environment tags of execution targets (`dev`, `uat`, `stg`, `prod` and custom
//! ones), their confirmation policy and its revision. The Rust port of `internal/environments`.
//! Owner: database module (FUG-672).
//! Callers: `fugue-database` (which connections get the prod treatment). The approval and shell
//! rule ports take a tag policy of their own shape; the host adapts this registry to them when it
//! wires one.

use std::collections::BTreeMap;
use std::sync::{PoisonError, RwLock};

use fugue_platform::errcode::{Code, Error};

/// The built-in tag of development targets.
pub const TAG_DEV: &str = "dev";
/// The built-in tag of acceptance targets.
pub const TAG_UAT: &str = "uat";
/// The built-in tag of staging targets.
pub const TAG_STG: &str = "stg";
/// The built-in tag of production targets; its policy cannot change.
pub const TAG_PROD: &str = "prod";

struct Entry {
    requires_confirmation: bool,
    revision: u64,
    locked: bool,
    built_in: bool,
}

struct Tags {
    sequence: u64,
    entries: BTreeMap<String, Entry>,
}

/// The tags and their policies. Safe to share.
pub struct Registry {
    tags: RwLock<Tags>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    /// The built-in tags: `dev` needs no confirmation, `uat`, `stg` and `prod` do, and `prod` is
    /// locked.
    pub fn new() -> Self {
        let built_in = |requires_confirmation, locked| Entry { requires_confirmation, revision: 1, locked, built_in: true };
        let entries = [
            (TAG_DEV, built_in(false, false)),
            (TAG_UAT, built_in(true, false)),
            (TAG_STG, built_in(true, false)),
            (TAG_PROD, built_in(true, true)),
        ];
        let entries = entries.into_iter().map(|(name, entry)| (name.to_owned(), entry)).collect();
        Self { tags: RwLock::new(Tags { sequence: 1, entries }) }
    }

    /// Whether an action on a target with this tag is confirmed. An empty or unknown tag is.
    pub fn requires_confirmation(&self, name: &str) -> bool {
        let tags = self.tags.read().unwrap_or_else(PoisonError::into_inner);
        tags.entries.get(name).is_none_or(|entry| entry.requires_confirmation)
    }

    /// Grows with every change of the tag's policy, also one that is taken back; 0 for an empty
    /// or unknown tag.
    pub fn policy_revision(&self, name: &str) -> u64 {
        let tags = self.tags.read().unwrap_or_else(PoisonError::into_inner);
        tags.entries.get(name).map_or(0, |entry| entry.revision)
    }

    /// Defines or changes the policy of a tag. `prod` refuses.
    pub fn set(&self, name: &str, requires_confirmation: bool) -> Result<(), Error> {
        required(name)?;
        let mut tags = self.tags.write().unwrap_or_else(PoisonError::into_inner);
        if tags.entries.get(name).is_some_and(|entry| entry.locked) {
            return Err(refused("cannot modify locked environment tag", name));
        }
        tags.sequence += 1;
        let revision = tags.sequence;
        let entry =
            tags.entries.entry(name.to_owned()).or_insert(Entry { requires_confirmation, revision, locked: false, built_in: false });
        entry.requires_confirmation = requires_confirmation;
        entry.revision = revision;
        Ok(())
    }

    /// Removes a tag of the user. A built-in one refuses.
    pub fn delete(&self, name: &str) -> Result<(), Error> {
        required(name)?;
        let mut tags = self.tags.write().unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = tags.entries.get(name) else { return Ok(()) };
        if entry.locked {
            return Err(refused("cannot delete locked environment tag", name));
        }
        if entry.built_in {
            return Err(refused("cannot delete built-in environment tag", name));
        }
        tags.entries.remove(name);
        Ok(())
    }
}

fn required(name: &str) -> Result<(), Error> {
    if name.is_empty() {
        return Err(Error::new(Code::InvalidArgument, "tag name is required"));
    }
    Ok(())
}

fn refused(what: &str, name: &str) -> Error {
    Error::new(Code::PermissionDenied, format!("{what}: {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_tags_and_the_unknown_ones() {
        let tags = Registry::new();
        assert!(!tags.requires_confirmation(TAG_DEV));
        for name in [TAG_UAT, TAG_STG, TAG_PROD, "", "qa", "DEV"] {
            assert!(tags.requires_confirmation(name), "{name:?}");
        }
        assert_eq!([tags.policy_revision(TAG_DEV), tags.policy_revision("qa"), tags.policy_revision("")], [1, 0, 0]);
    }

    #[test]
    fn a_change_and_its_reversal_both_move_the_revision() {
        let tags = Registry::new();
        assert!(tags.set(TAG_STG, false).is_ok());
        let changed = tags.policy_revision(TAG_STG);
        assert!(!tags.requires_confirmation(TAG_STG) && changed == 2);
        assert!(tags.set(TAG_STG, true).is_ok());
        assert_eq!((tags.requires_confirmation(TAG_STG), tags.policy_revision(TAG_STG)), (true, 3));
        assert!(tags.set("qa", false).is_ok());
        assert_eq!((tags.requires_confirmation("qa"), tags.policy_revision("qa")), (false, 4));
        assert!(tags.delete("qa").is_ok() && tags.delete("qa").is_ok());
        assert!(tags.requires_confirmation("qa"));
    }

    #[test]
    fn prod_is_locked_and_built_ins_stay() {
        let tags = Registry::new();
        assert_eq!(tags.set(TAG_PROD, false).map_err(|e| e.code()), Err(Code::PermissionDenied));
        assert_eq!(tags.policy_revision(TAG_PROD), 1);
        for name in [TAG_DEV, TAG_UAT, TAG_STG, TAG_PROD] {
            assert_eq!(tags.delete(name).map_err(|e| e.code()), Err(Code::PermissionDenied), "{name}");
        }
        assert_eq!(tags.set("", true).map_err(|e| e.code()), Err(Code::InvalidArgument));
        assert_eq!(tags.delete("").map_err(|e| e.code()), Err(Code::InvalidArgument));
        assert!(tags.requires_confirmation(TAG_PROD));
    }
}
