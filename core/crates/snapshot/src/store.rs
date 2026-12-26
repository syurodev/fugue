//! The shadow repositories under the data directory, and what every call on them shares.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::{self, Result};
use crate::exclude::Protected;
use crate::git::{user_files, Availability, Git, HostEnv};
use crate::limits::Limits;
use crate::repo::{project_key, Context, Repo};

/// What the engine is built from.
#[derive(Debug, Clone)]
pub struct Config {
    /// The directory of the shadow repositories, in the data directory.
    pub dir: PathBuf,
    pub git: Availability,
    pub env: HostEnv,
    pub limits: Limits,
    /// Directories no snapshot may read, such as the data directory.
    pub protected: Vec<PathBuf>,
}

/// The shadow repositories under one directory. There is one for a data directory: two would not
/// take turns on a repository.
pub struct Store {
    dir: PathBuf,
    git: Availability,
    env: HostEnv,
    limits: Arc<Limits>,
    protected: Arc<Protected>,
    repos: Mutex<HashMap<String, Arc<Repo>>>,
}

impl Store {
    pub fn new(config: Config) -> Self {
        let mut protected = config.protected;
        protected.push(config.dir.clone());
        Self {
            protected: Arc::new(Protected::new(&protected)),
            dir: config.dir,
            git: config.git,
            env: config.env,
            limits: Arc::new(config.limits),
            repos: Mutex::default(),
        }
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    pub(crate) fn protected(&self) -> &Arc<Protected> {
        &self.protected
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// What the commands of one call are given. The user's ignore file is looked up each time, as
    /// the user may change it.
    pub(crate) async fn context(&self) -> Result<Context> {
        let Some(program) = self.git.path.clone().filter(|_| self.git.reason.is_empty()) else {
            return Err(error::unavailable("git is unavailable"));
        };
        let (excludes, attributes) = user_files(&program, &self.env, self.limits.git_timeout).await;
        let git = Git {
            program,
            path: self.env.path.clone(),
            no_home: self.dir.join(".no-home"),
            excludes,
            attributes,
            timeout: self.limits.git_timeout,
            held: None,
        };
        let home = self.env.home.as_ref().and_then(|home| std::fs::canonicalize(home).ok());
        let baselines = Arc::default();
        let (limits, protected) = (Arc::clone(&self.limits), Arc::clone(&self.protected));
        Ok(Context { git, limits, protected, home, baselines, check_within: None })
    }

    /// The repository of one work tree. A tree inside a protected directory is refused, and so is a
    /// path that is not the canonical one: a session's directory that became a link must not take
    /// the snapshot elsewhere.
    pub(crate) fn repo(&self, work_tree: &Path) -> Result<Arc<Repo>> {
        let (key, real) = project_key(work_tree)?;
        if real != work_tree {
            return Err(error::invalid("the project path is not canonical"));
        }
        if self.protected.covers(&real) {
            return Err(error::invalid("the project is inside a protected directory"));
        }
        Ok(self.entry(key, real))
    }

    pub(crate) fn entry(&self, key: String, work_tree: PathBuf) -> Arc<Repo> {
        let mut repos = self.repos.lock().unwrap_or_else(PoisonError::into_inner);
        let git_dir = self.dir.join(&key);
        let held = repos.entry(key).or_insert_with(|| Arc::new(Repo::new(work_tree.clone(), git_dir)));
        // Maintenance may have made the entry for a shadow that did not name its project.
        if held.work_tree.as_os_str().is_empty() && !work_tree.as_os_str().is_empty() {
            *held = Arc::new(held.of(work_tree));
        }
        Arc::clone(held)
    }
}
