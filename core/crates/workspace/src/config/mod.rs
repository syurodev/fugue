//! `fugue.toml`, `config.toml` and the merged configuration: four tiers, the accepted copy's
//! strict reading and the field patches.

mod decode;
mod diff;
pub(crate) mod glob;
mod locate;
mod merge;
mod patch;
mod patch_scan;
mod roots_toml;
mod secret;
mod table;
mod types;
mod validate;

use std::os::fd::{AsFd, OwnedFd};

use sha2::{Digest, Sha256};

use crate::{fsys, Error, Kind, Result};

pub use diff::PolicyDiff;
pub use glob::matches as path_matches;
pub use patch::{patch_toml, Patch, PatchValue};
pub use secret::contains_secret;
pub use types::*;

pub(crate) use decode::Layer;
pub(crate) use diff::diff_policy;
pub(crate) use locate::Step;
pub(crate) use merge::{default_config, merge};
pub(crate) use roots_toml::{quoted, rewrite_roots};
pub(crate) use validate::is_printable_name;

/// The largest configuration file that is read.
pub const CONFIG_MAX_BYTES: usize = 1 << 20;

/// The lowercase hex SHA-256 of `content`.
pub(crate) fn hash(content: &[u8]) -> String {
    Sha256::digest(content).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Reads and validates one file of `tier`.
pub(crate) fn decode(tier: Tier, raw: &[u8], home: &str) -> Result<Layer> {
    if raw.len() > CONFIG_MAX_BYTES {
        return Err(Error::new(Kind::ConfigTooLarge, "the configuration file exceeds 1 MiB"));
    }
    let layer = decode::decode(tier, raw)?;
    validate::validate(tier, &layer, home)?;
    Ok(layer)
}

/// Whether `raw` is a valid file of the global, workspace or session tier.
pub fn validate_config(tier: Tier, raw: &[u8]) -> Result<()> {
    if tier == Tier::Default {
        return Err(Error::new(Kind::ConfigInvalid, "the default tier is embedded"));
    }
    validate::accounts_apart(&decode(tier, raw, "")?)
}

/// The bytes of a configuration file in `dir`, `None` when there is none. A symlink or anything
/// that is not a regular file is refused.
pub(crate) fn read_optional(dir: &OwnedFd, name: &str) -> Result<Option<Vec<u8>>> {
    let refused = || Error::new(Kind::ConfigInvalid, "the configuration file is not a readable regular file");
    match fsys::stat_at(dir.as_fd(), name.as_ref()) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(refused()),
        Ok(_) => {}
    }
    let (mut file, _) = fsys::open_regular_at(dir.as_fd(), name.as_ref()).map_err(|_| refused())?;
    let raw = fsys::read_up_to(&mut file, CONFIG_MAX_BYTES + 1).map_err(|_| refused())?;
    if raw.len() > CONFIG_MAX_BYTES {
        return Err(Error::new(Kind::ConfigTooLarge, "the configuration file exceeds 1 MiB"));
    }
    Ok(Some(raw))
}
