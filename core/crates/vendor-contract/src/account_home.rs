//! The home directory of an extra account: its own sign-in, with the primary home's settings,
//! plugins and skills linked in. Credentials are never linked or read.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use fugue_platform::errcode::{Code, Error};

use crate::port::AccountHome;

/// The identifier of each vendor's primary account.
pub const DEFAULT_ACCOUNT_ID: &str = "default";
const MAX_ACCOUNT_ID: usize = 64;

/// Shown when the user opts into several accounts per vendor.
pub const MULTI_ACCOUNT_TERMS_WARNING: &str = "Using multiple accounts per vendor is opt-in: Anthropic prohibits account sharing and assumes ordinary, individual usage, and OpenAI may limit paid accounts per device. Only use accounts you personally own; every account switch is logged.";

/// Only Claude and Codex keep their sign-in inside the account home.
pub fn supports_extra_accounts(vendor: &str) -> bool {
    vendor == crate::CLAUDE || vendor == crate::CODEX
}

/// An extra account id is one safe directory segment.
pub fn validate_account_id(id: &str) -> Result<(), Error> {
    let refuse = |message: &'static str| Err(Error::new(Code::InvalidArgument, message));
    if id.is_empty() || id.len() > MAX_ACCOUNT_ID {
        return refuse("account ID must be 1..64 characters");
    }
    if id == DEFAULT_ACCOUNT_ID {
        return refuse("account ID \"default\" is reserved for the primary account");
    }
    if id.contains("..") || id.contains(['/', '\\']) {
        return refuse("account ID must not contain path separators or '..'");
    }
    let good = |(at, b): (usize, u8)| b.is_ascii_alphanumeric() || (at > 0 && b"._-".contains(&b));
    if !id.bytes().enumerate().all(good) {
        return refuse("account ID must start with an ASCII letter or digit and contain only letters, digits, '.', '_' or '-'");
    }
    Ok(())
}

/// The vendor's default home under the user's home, `None` when it has none.
pub fn default_primary_home(user_home: &Path, vendor: &str) -> Option<PathBuf> {
    let name = match vendor {
        crate::CLAUDE => ".claude",
        crate::CODEX => ".codex",
        _ => return None,
    };
    (!user_home.as_os_str().is_empty()).then(|| user_home.join(name))
}

fn shared_items(vendor: &str) -> &'static [&'static str] {
    match vendor {
        crate::CLAUDE => &["settings.json", "settings.local.json", "plugins", "skills", "commands", "CLAUDE.md"],
        crate::CODEX => &["config.toml", "instructions.md", "skills", "rules"],
        _ => &[],
    }
}

fn internal(message: &'static str, cause: std::io::Error) -> Error {
    Error::wrap(Code::Internal, message, cause)
}

/// Creates `base/parts...` at mode 0700, refusing a symlink or a file on the way, and a
/// directory of another owner than `base`. A directory that stands open to others is closed.
fn safe_subdir(base: &Path, parts: &[&str]) -> Result<PathBuf, Error> {
    let owner = fs::metadata(base).map_err(|e| internal("inspect the data directory", e))?.uid();
    let mut current = base.to_owned();
    for part in parts {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(info) if info.file_type().is_symlink() => {
                return Err(Error::new(Code::PermissionDenied, "vendor home path component must not be a symlink"));
            }
            Ok(info) if !info.is_dir() => {
                return Err(Error::new(Code::FailedPrecondition, "vendor home path component is not a directory"));
            }
            Ok(info) => keep_private(&current, &info, owner)?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                fs::DirBuilder::new().mode(0o700).create(&current).map_err(|e| internal("create vendor home directory", e))?;
            }
            Err(error) => return Err(internal("inspect vendor home directory", error)),
        }
    }
    Ok(current)
}

pub(crate) fn keep_private(dir: &Path, info: &fs::Metadata, owner: u32) -> Result<(), Error> {
    if info.uid() != owner {
        return Err(Error::new(Code::PermissionDenied, "vendor home directory belongs to another user"));
    }
    if info.mode() & 0o7777 != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| internal("close the vendor home directory", e))?;
    }
    Ok(())
}

/// The sign-in of a home is its own: a file that is a link, or has a second name, is another's.
fn own_credentials(home: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(home.join(".credentials.json")) {
        Ok(info) if info.file_type().is_symlink() || (info.is_file() && info.nlink() > 1) => {
            Err(Error::new(Code::PermissionDenied, "the credential file of a vendor home must not be a link"))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(internal("inspect the vendor credential file", error)),
    }
}

/// Prepares `<data_dir>/vendor-homes/<vendor>/<account>` and links the primary home's shared items.
pub fn prepare_extra_home(data_dir: &Path, vendor: &str, account: &str, primary: Option<&Path>) -> Result<AccountHome, Error> {
    if !data_dir.is_absolute() {
        return Err(Error::new(Code::InvalidArgument, "data directory must be an absolute path"));
    }
    if ![crate::CLAUDE, crate::CODEX, crate::AGY].contains(&vendor) {
        return Err(Error::new(Code::InvalidArgument, "unknown vendor for extra account home"));
    }
    if !supports_extra_accounts(vendor) {
        return Err(Error::new(Code::FailedPrecondition, "vendor supports a single account only"));
    }
    validate_account_id(account)?;
    let extra = safe_subdir(data_dir, &["vendor-homes", vendor, account])?;
    own_credentials(&extra)?;
    if let Some(primary) = primary {
        if fs::symlink_metadata(primary).is_ok_and(|i| i.is_dir()) {
            for item in shared_items(vendor) {
                link(&primary.join(item), &extra.join(item))?;
            }
        }
    }
    let config_dir = extra.into_os_string().into_string().map_err(|_| Error::new(Code::InvalidArgument, "data directory must be UTF-8"))?;
    Ok(AccountHome { config_dir })
}

/// Links a primary item that exists and is no symlink itself, unless the target is taken.
fn link(source: &Path, target: &Path) -> Result<(), Error> {
    let real = fs::symlink_metadata(source).is_ok_and(|i| !i.file_type().is_symlink());
    if !real || fs::symlink_metadata(target).is_ok() {
        return Ok(());
    }
    match std::os::unix::fs::symlink(source, target) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(internal("symlink shared vendor settings", error)),
        _ => Ok(()),
    }
}
