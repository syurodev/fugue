//! The life of a workspace: creating it, loading it with the accepted copy in mind, changing its
//! configuration and removing it.

mod delete;
mod load;
mod permissions;
mod roots;
mod store;
mod update;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fugue_platform::clock::{rfc3339_utc, Clock};
use fugue_platform::ids::IdGenerator;

use crate::config::{self, EffectiveConfig, PolicyDiff, Tier};
use crate::files::PathLocks;
use crate::fsys;
use crate::root::{missing_names, validate_root};
use crate::workspacemd::workspace_md;
use crate::{Error, Kind, Paths, Result, Root, RootSpec};

pub use delete::Removal;
pub use store::{Record, Records};

/// A loaded workspace. `config` is what applies now: an edit that waits for confirmation is not
/// in it. It has no `Debug`: it holds paths and command lines.
#[derive(Clone)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    pub roots: Vec<Root>,
    pub config: EffectiveConfig,
    pub config_revision: i64,
    pub policy_revision: i64,
    pub config_hash: String,
    pub accepted_config_hash: String,
    pub missing_roots: Vec<String>,
    /// The roots that must not be used, and why.
    pub invalid_roots: BTreeMap<String, Error>,
    pub pending_confirmation: bool,
    pub policy_diff: Vec<PolicyDiff>,
    /// Why the file on disk could not be read; the accepted copy applies meanwhile.
    pub config_error: Option<Error>,
    pub created_at: String,
}

/// Told that the policy of a workspace changed, so that the grants of its sessions end. It is
/// called right after the change is stored and must not block.
pub type PolicyChanged = Arc<dyn Fn(&str) + Send + Sync>;

/// Called with a workspace ID before its files are touched. Tests of the host block in it to
/// stand for a file system that does not answer.
pub type Probe = Arc<dyn Fn(&str) + Send + Sync>;

/// The ID of a workspace that is about to be made, which only this crate can make.
pub struct NewId(String);

impl NewId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The workspaces of one host.
pub struct Workspaces {
    pub(crate) paths: Paths,
    /// The user's home, for `~` in root paths.
    pub(crate) home: String,
    pub(crate) temp_dir: PathBuf,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) ids: Arc<dyn IdGenerator>,
    pub(crate) policy_changed: PolicyChanged,
    pub(crate) probe: Probe,
    /// Whether a load records what it finds in `fugue.toml`.
    pub(crate) records: bool,
    pub(crate) locks: PathLocks,
}

impl Workspaces {
    pub fn new(
        paths: Paths,
        user_home: &std::path::Path,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        policy_changed: PolicyChanged,
    ) -> Self {
        Self {
            paths,
            home: user_home.to_string_lossy().into_owned(),
            temp_dir: std::env::temp_dir(),
            clock,
            ids,
            policy_changed,
            probe: Arc::new(|_| {}),
            records: true,
            locks: PathLocks::default(),
        }
    }

    /// [`Workspaces::new`] whose loads record nothing of a configuration: no hash, no revision, no
    /// accepted copy. For a second model of the same workspaces, which reads while the first
    /// changes them: what it recorded would stop a change between its two writes, and leave the
    /// record naming a copy that is gone.
    #[must_use]
    pub fn without_recording(mut self) -> Self {
        self.records = false;
        self
    }

    /// [`Workspaces::new`] that tells `probe` before the files of a workspace are touched.
    #[must_use]
    pub fn probed_by(mut self, probe: Probe) -> Self {
        self.probe = probe;
        self
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub(crate) fn new_id(&self) -> Result<String> {
        self.ids.new_id().map_err(|_| Error::new(Kind::WriteFailed, "no random ID could be made"))
    }

    /// Replaces a file of a directory Fugue owns, readable by the user alone.
    pub(crate) fn replace(&self, dir: &std::path::Path, name: &str, content: &[u8]) -> Result<()> {
        let failed = || Error::new(Kind::OwnershipInvalid, "a workspace file could not be written");
        let dir = fsys::open_dir(dir).map_err(|_| failed())?;
        fsys::replace(std::os::fd::AsFd::as_fd(&dir), name.as_ref(), content, 0o600, &self.new_id()?).map_err(|_| failed())
    }

    /// For [`Workspaces::create_as`]: a host can take what it holds for a workspace before the
    /// workspace can be seen.
    pub fn new_workspace_id(&self) -> Result<NewId> {
        self.new_id().map(NewId)
    }

    /// Creates the directory of a new workspace, its `fugue.toml`, the accepted copy and the
    /// record.
    pub fn create(&self, db: &impl Records, name: &str, specs: &[RootSpec]) -> Result<Workspace> {
        self.create_as(db, self.new_workspace_id()?, name, specs)
    }

    /// [`Workspaces::create`] under an ID made beforehand.
    pub fn create_as(&self, db: &impl Records, NewId(id): NewId, name: &str, specs: &[RootSpec]) -> Result<Workspace> {
        if name.is_empty() || !config::is_printable_name(name) {
            return Err(Error::new(Kind::RootInvalid, "a workspace name must have 1 to 200 printable characters and no '`'"));
        }
        let roots = self.validate_all(specs)?;
        let content = initial_toml(name, &roots)?;
        // Refuses, among others, a name that holds a secret, before anything is made.
        let layer = config::decode(Tier::Workspace, &content, &self.home)?;

        (self.probe)(&id);
        permissions::create_dirs(&self.paths.workspaces_dir)?;
        permissions::create_dirs(&self.paths.scratch_dir(&id))?;
        let dir = self.paths.workspace_dir(&id);
        self.replace(&dir, "fugue.toml", &content)?;
        self.replace(&dir, "WORKSPACE.md", workspace_md(&id, name, &roots).as_bytes())?;
        permissions::check(&self.paths, &id)?;
        self.write_accepted(&id, &content)?;

        let hash = config::hash(&content);
        let record = Record {
            id: id.clone(),
            config_revision: 1,
            policy_revision: 1,
            config_hash: hash.clone(),
            accepted_hash: hash,
            missing_roots: missing_names(&roots),
            created_at: rfc3339_utc(self.clock.now()),
        };
        let row = record.clone();
        db.run(move |db| store::insert(db, &row))?;
        // The global file says nothing of what is announced.
        self.tell_stored(db, &record, None, layer, &content);
        self.get(db, &id)
    }

    /// Roots that must all be usable.
    fn validate_all(&self, specs: &[RootSpec]) -> Result<Vec<Root>> {
        let mut roots = Vec::with_capacity(specs.len());
        for spec in specs {
            let root = validate_root(spec, &self.home, &self.paths, &roots).map_err(|mut err| {
                if err.kind == Kind::RootMissing {
                    err.kind = Kind::RootInvalid;
                }
                err
            })?;
            roots.push(root);
        }
        Ok(roots)
    }

    /// The IDs of every workspace, oldest first. It reads the database only.
    pub fn ids(&self, db: &impl Records) -> Result<Vec<String>> {
        db.run(|db| Ok(store::list(db)?.into_iter().map(|record| record.id).collect()))
    }

    /// Every workspace, oldest first.
    pub fn list(&self, db: &impl Records) -> Result<Vec<Workspace>> {
        self.ids(db)?.iter().map(|id| self.get(db, id)).collect()
    }

    /// The canonical directory a vendor session starts in.
    pub fn session_cwd(&self, db: &impl Records, id: &str, root_name: &str) -> Result<PathBuf> {
        let workspace = self.get(db, id)?;
        if let Some(err) = workspace.config_error {
            return Err(err);
        }
        if workspace.pending_confirmation || workspace.config_hash != workspace.accepted_config_hash {
            return Err(Error::new(Kind::ConfigUnconfirmed, "the workspace configuration waits for confirmation"));
        }
        let root = match (root_name, workspace.roots.as_slice()) {
            ("", []) => return Err(Error::new(Kind::RootMissing, "the workspace has no configured roots")),
            ("", [only]) => only,
            ("", _) => return Err(Error::new(Kind::RootInvalid, "the workspace has several roots; name one")),
            (name, roots) => roots.iter().find(|root| root.name == name).ok_or_else(|| Error::new(Kind::RootInvalid, "root not found"))?,
        };
        if let Some(err) = workspace.invalid_roots.get(&root.name) {
            return Err(err.clone());
        }
        if crate::root::is_missing(root) {
            let mut missing = missing_names(&workspace.roots);
            if !missing.contains(&root.name) {
                missing.push(root.name.clone());
            }
            let id = id.to_owned();
            db.run(move |db| store::set_missing(db, &id, &missing))?;
            return Err(Error::new(Kind::RootMissing, "the root is missing on disk"));
        }
        Ok(PathBuf::from(&root.path))
    }
}

/// The `fugue.toml` of a new workspace.
pub(crate) fn initial_toml(name: &str, roots: &[Root]) -> Result<Vec<u8>> {
    let head = format!("name = {}\n", config::quoted(name));
    config::rewrite_roots(head.as_bytes(), roots)
}
