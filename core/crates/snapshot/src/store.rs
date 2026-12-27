//! The shadow repositories under the data directory, and what every call on them shares.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::{self, Result};
use crate::exclude::{dot_links, placed, Protected};
use crate::git::{harmless, user_files, Availability, Git, Groups, HostEnv};
use crate::limits::Limits;
use crate::looks::{Look, Looks};
#[cfg(test)]
use crate::repo::project_key;
use crate::repo::{Context, Repo};

/// What the engine is built from.
#[derive(Debug, Clone)]
pub struct Config {
    /// The directory of the shadow repositories, in the data directory.
    pub dir: PathBuf,
    pub git: Availability,
    pub env: HostEnv,
    pub limits: Limits,
    /// Directories no snapshot may read, such as the data directory. A relative one is taken against
    /// each directory of a call.
    pub protected: Vec<PathBuf>,
}

/// The shadow repositories under one directory. There is one for a data directory: two would not
/// take turns on a repository.
pub struct Store {
    dir: PathBuf,
    git: Availability,
    env: HostEnv,
    limits: Arc<Limits>,
    /// The protected places as configured: each call resolves them anew.
    protected: Arc<[PathBuf]>,
    looks: Arc<Looks>,
    repos: Mutex<HashMap<String, Arc<Repo>>>,
    /// The git commands under way.
    pub(crate) groups: Groups,
}

impl Store {
    pub fn new(config: Config) -> Self {
        let mut protected = config.protected;
        protected.push(config.dir.clone());
        Self {
            protected: protected.into(),
            looks: Arc::new(Looks::new(config.limits.turn_cap)),
            dir: config.dir,
            git: config.git,
            env: config.env,
            limits: Arc::new(config.limits),
            repos: Mutex::default(),
            groups: Groups::default(),
        }
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    pub(crate) fn looks(&self) -> &Arc<Looks> {
        &self.looks
    }

    /// The protected places as they are now, for snapshots of `roots`: one that became a link is
    /// covered where it leads. The links of the home's dot entries are followed only when one of
    /// `roots` is that home or holds it.
    pub(crate) async fn protected(&self, roots: &[&Path]) -> Result<Arc<Protected>> {
        let (places, home) = (Arc::clone(&self.protected), self.env.home.clone());
        let at: Vec<PathBuf> = roots.iter().map(|root| root.to_path_buf()).collect();
        let named = self.looks.run(Look::Name, &self.dir, move || Protected::new(&placed(&places, &at), home.as_deref()));
        let mut protected = named.await?;
        if let Some(home) = self.env.home.as_ref().filter(|_| protected.reaches_home(roots)) {
            let at = home.clone();
            protected.link(self.looks.run(Look::Links, home, move || dot_links(&at)).await?);
        }
        Ok(Arc::new(protected))
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// What the commands of one call on `roots` are given. The user's ignore file is looked up each
    /// time, as the user may change it.
    pub(crate) async fn context(&self, roots: &[&Path]) -> Result<Context> {
        let Some(program) = self.git.path.clone().filter(|_| self.git.reason.is_empty()) else {
            return Err(error::unavailable("git is unavailable"));
        };
        let (excludes, attributes) = user_files(&program, &self.env, self.limits.git_timeout).await;
        // Off the async threads: a home or a rules file on a mount that does not answer would hold
        // one.
        let home = self.env.home.clone();
        let looked = self.looks.run(Look::Name, &self.dir, move || {
            (home.and_then(|home| std::fs::canonicalize(home).ok()), harmless(excludes), harmless(attributes))
        });
        let (home, excludes, attributes) = looked.await?;
        let git = Git {
            program,
            path: self.env.path.clone(),
            no_home: self.dir.join(".no-home"),
            excludes,
            attributes,
            timeout: self.limits.git_timeout,
            held: None,
            groups: self.groups.clone(),
        };
        let baselines = Arc::default();
        let (limits, protected) = (Arc::clone(&self.limits), self.protected(roots).await?);
        let looks = Arc::clone(&self.looks);
        Ok(Context { git, limits, protected, looks, home, baselines, check_within: None })
    }

    /// The repository of one work tree. A tree inside a protected directory is refused, and so is a
    /// path that is not the canonical one: a session's directory that became a link must not take
    /// the snapshot elsewhere. It reads the file system, under [`Store::looks`].
    pub(crate) fn repo_of(&self, work_tree: &Path, key: String, real: PathBuf, protected: &Protected) -> Result<Arc<Repo>> {
        if real != work_tree {
            return Err(error::invalid("the project path is not canonical"));
        }
        if protected.covers(&real) {
            return Err(error::invalid("the project is inside a protected directory"));
        }
        Ok(self.entry(key, real))
    }

    #[cfg(test)]
    pub(crate) fn repo(&self, work_tree: &Path) -> Result<Arc<Repo>> {
        let (key, real) = project_key(work_tree)?;
        self.repo_of(work_tree, key, real, &Protected::new(&self.protected, self.env.home.as_deref()))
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
