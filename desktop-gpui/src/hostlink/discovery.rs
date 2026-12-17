//! Finding the host the way the Go client does (`pkg/client` `DataDir` and `ReadHostFile`, and the
//! TypeScript `desktop/src/hostlink/socket.ts`): the data directory is `$SYNX_FUGUE_DATA_DIR` when set
//! (it must be absolute), else `<user config dir>/Fugue`; the socket path is `socket_path` in
//! `<data dir>/host.json`.

use std::env;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::error::LinkError;
use super::trust::read_trusted_host_file;

pub const ENV_DATA_DIR: &str = "SYNX_FUGUE_DATA_DIR";
const DATA_DIR_NAME: &str = "Fugue";

/// Go's `filepath.Clean` for an absolute path: drops `.` and empty parts and resolves `..` lexically.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => out.push(name),
            _ => {}
        }
    }
    out
}

/// Go's `os.UserConfigDir`: `$XDG_CONFIG_HOME` (which must be absolute) or `$HOME/.config` on Linux,
/// `$HOME/Library/Application Support` on macOS. An empty variable counts as unset.
fn user_config_dir(get: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, LinkError> {
    let non_empty = |key: &str| get(key).filter(|v| !v.is_empty());
    if cfg!(target_os = "macos") {
        let home = non_empty("HOME").ok_or(LinkError::Discovery("$HOME is not defined"))?;
        return Ok(Path::new(&home).join("Library/Application Support"));
    }
    match non_empty("XDG_CONFIG_HOME") {
        Some(dir) if Path::new(&dir).is_absolute() => Ok(PathBuf::from(dir)),
        Some(_) => Err(LinkError::Discovery("$XDG_CONFIG_HOME is not an absolute path")),
        None => {
            let home = non_empty("HOME").ok_or(LinkError::Discovery("neither $XDG_CONFIG_HOME nor $HOME is defined"))?;
            Ok(Path::new(&home).join(".config"))
        }
    }
}

/// The data directory a client looks for `host.json` in. The environment comes in as a function so the
/// rule reads no process state implicitly.
pub fn data_dir_from(get: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, LinkError> {
    if let Some(dir) = get(ENV_DATA_DIR) {
        let dir = PathBuf::from(dir);
        if !dir.is_absolute() {
            return Err(LinkError::Discovery("SYNX_FUGUE_DATA_DIR must be an absolute path"));
        }
        return Ok(clean(&dir));
    }
    Ok(user_config_dir(get)?.join(DATA_DIR_NAME))
}

pub fn data_dir() -> Result<PathBuf, LinkError> {
    data_dir_from(&|key| env::var_os(key))
}

#[derive(Deserialize)]
struct HostFile {
    #[serde(default)]
    socket_path: String,
}

/// The socket path from the trusted `host.json` of `data_dir`.
pub fn socket_path(data_dir: &Path) -> Result<PathBuf, LinkError> {
    let bytes = read_trusted_host_file(data_dir)?;
    let file: HostFile = serde_json::from_slice(&bytes).map_err(|_| LinkError::Discovery("host.json is not valid"))?;
    if file.socket_path.is_empty() {
        return Err(LinkError::Discovery("host.json has no socket_path"));
    }
    Ok(PathBuf::from(file.socket_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(value: Option<&'static str>) -> impl Fn(&str) -> Option<OsString> {
        move |key| (key == ENV_DATA_DIR).then(|| value.map(OsString::from)).flatten()
    }

    #[test]
    fn a_relative_or_empty_data_dir_is_refused() {
        for bad in ["relative/dir", "", "./x"] {
            assert!(matches!(data_dir_from(&env(Some(bad))), Err(LinkError::Discovery(_))), "{bad:?}");
        }
    }

    #[test]
    fn an_absolute_data_dir_is_cleaned() {
        assert_eq!(data_dir_from(&env(Some("/a/b/../c"))).unwrap(), PathBuf::from("/a/c"));
    }

    #[test]
    fn clean_resolves_dots_lexically() {
        assert_eq!(clean(Path::new("/a/../b/./c")), PathBuf::from("/b/c"));
        assert_eq!(clean(Path::new("/../..")), PathBuf::from("/"));
    }
}
