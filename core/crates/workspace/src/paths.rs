//! Where the workspaces live.

use std::path::{Path, PathBuf};

use crate::config::{self, Tier};
use crate::fsys;
use crate::{Error, Kind, Result};

/// The directories of the workspace model. All are absolute.
#[derive(Clone)]
pub struct Paths {
    /// The user's Fugue directory, `~/Fugue` unless moved.
    pub fugue_home: PathBuf,
    /// Holds one directory per workspace.
    pub workspaces_dir: PathBuf,
    /// The runtime directory: a local image or file is never read from it, and nothing in it is
    /// written.
    pub runtime_dir: PathBuf,
    /// The database, the vault and the accepted copies.
    pub data_dir: PathBuf,
    /// What is Fugue's own outside the data directory: nothing in these is read either.
    pub(crate) private_dirs: Vec<PathBuf>,
}

fn absolute(path: &Path) -> Result<PathBuf> {
    match path.to_str() {
        Some(text) if path.is_absolute() => Ok(PathBuf::from(clean(text))),
        _ => Err(Error::new(Kind::PathDenied, "a Fugue directory must be an absolute path")),
    }
}

/// Go's `filepath.Clean` for an absolute path: the text alone, nothing is looked up.
pub(crate) fn clean(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    format!("/{}", parts.join("/"))
}

/// `~` and `~/...` under `home`; anything else unchanged.
pub(crate) fn expand_home(path: &str, home: &str) -> String {
    match path.strip_prefix('~') {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => clean(&format!("{home}/{rest}")),
        _ => path.to_owned(),
    }
}

impl Paths {
    /// Resolves the directories. `fugue_home` is the value of the environment variable that moves
    /// the Fugue directory, if set; `config.toml` there may move the workspaces.
    pub fn resolve(fugue_home: Option<&str>, user_home: &Path, data_dir: &Path, runtime_dir: &Path) -> Result<Self> {
        let user_home = absolute(user_home)?;
        let fugue_home = match fugue_home.filter(|value| !value.is_empty()) {
            Some(value) => absolute(Path::new(value))?,
            None => user_home.join("Fugue"),
        };
        let runtime_dir = absolute(runtime_dir)?;
        let mut paths = Self {
            workspaces_dir: fugue_home.join("workspaces"),
            fugue_home,
            // The other files of the runtime directory are not Fugue's.
            private_dirs: vec![runtime_dir.join("fugue")],
            runtime_dir,
            data_dir: absolute(data_dir)?,
        };
        if let Some(moved) = paths.configured_workspaces_dir(&user_home)? {
            paths.workspaces_dir = moved;
        }
        Ok(paths)
    }

    /// Keeps `dir` from being read, written or watched through any root: where the host has a
    /// socket, or the whole runtime directory when it is one Fugue made for itself.
    pub fn keep_unread(&mut self, dir: &Path) -> Result<()> {
        self.private_dirs.push(absolute(dir)?);
        Ok(())
    }

    fn configured_workspaces_dir(&self, user_home: &Path) -> Result<Option<PathBuf>> {
        let home = user_home.to_str().unwrap_or_default();
        let dir = match fsys::open_dir(&self.fugue_home) {
            Ok(dir) => dir,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::new(Kind::ConfigInvalid, "the Fugue directory could not be opened")),
        };
        let Some(raw) = config::read_optional(&dir, "config.toml")? else {
            return Ok(None);
        };
        let tier = config::decode(Tier::Global, &raw, home)?;
        tier.host.workspaces_dir.filter(|value| !value.is_empty()).map(|value| absolute(Path::new(&expand_home(&value, home)))).transpose()
    }

    pub fn workspace_dir(&self, id: &str) -> PathBuf {
        self.workspaces_dir.join(id)
    }

    pub fn scratch_dir(&self, id: &str) -> PathBuf {
        self.workspace_dir(id).join("scratch")
    }

    pub fn config_path(&self, id: &str) -> PathBuf {
        self.workspace_dir(id).join("fugue.toml")
    }

    /// Holds the accepted copy of a workspace's configuration.
    pub fn accepted_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join("workspaces").join(id)
    }
}
