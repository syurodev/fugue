//! The repositories inside a session's directory that the host records as directories of their
//! own: a snapshot of the outer one does not see into them.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::time::timeout;

use crate::error::{self, Result};
use crate::exclude::is_denied;
use crate::looks::Look;
use crate::repo::{project_key, Cancel};
use crate::safefs::Tree;
use crate::turns::Turns;
use crate::walk::{walk, Bounds};

/// How far a search goes.
#[derive(Debug, Clone, Copy)]
pub struct NestedBounds {
    /// The levels below the directory that are looked at.
    pub depth: usize,
    pub repositories: usize,
}

impl Default for NestedBounds {
    fn default() -> Self {
        Self { depth: 3, repositories: 64 }
    }
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NestedRepositories {
    /// Canonical paths, the shallow ones first.
    pub paths: Vec<PathBuf>,
    /// A bound was reached, so there may be more.
    pub truncated: bool,
}

impl Turns {
    /// The repositories and submodules inside `root`, within the turn cap. No link is followed, the
    /// denied and the protected directories are not entered, and linked working trees and bare
    /// repositories are left out.
    pub async fn nested_repositories(&self, root: &Path, bounds: NestedBounds) -> Result<NestedRepositories> {
        // A directory that used up a cap a moment ago is not walked again.
        self.backoff().check(root, self.clock.now())?;
        let limits = self.store.limits();
        let entries = limits.max_files.saturating_mul(2);
        let bounds = Bounds { entries, depth: bounds.depth, repositories: bounds.repositories, refuse_special: false };
        // Dropped with the call, so that the walk ends too.
        let cancel = Cancel::new();
        let stop = Arc::clone(&cancel.0);
        let search = async {
            let protected = self.store.protected().await?;
            let named = root.to_path_buf();
            let walked = self.store.looks().run(Look::Search, root, move || {
                let (_, real) = project_key(&named)?;
                if real != named || protected.covers(&real) {
                    return Err(error::invalid("the project cannot be searched"));
                }
                let tree = Tree::open(&real).map_err(|err| error::io("open the project", &err))?;
                let prune = |dir: &[u8]| is_denied(dir) || protected.hides(&real, &real.join(OsStr::from_bytes(dir)));
                let found = walk(&tree, &real, &prune, bounds, &stop)?;
                let paths = found.repositories.iter().map(|repository| real.join(OsStr::from_bytes(&repository.path))).collect();
                Ok(NestedRepositories { paths, truncated: found.truncated })
            });
            walked.await?
        };
        timeout(limits.turn_cap, search).await.map_err(|_| error::timed_out("the search for repositories"))?
    }
}
