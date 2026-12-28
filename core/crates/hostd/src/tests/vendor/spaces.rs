//! The workspaces of the runtime's tests: a model over the data directory, read on the storage
//! thread, without the workspace service of the host.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_storage::rusqlite::Connection;
use fugue_storage::Store;
use fugue_workspace::{read_git_checkout, Checkout, Error, Paths, Result, Workspace, Workspaces};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::fake::Vendor;
use crate::services::vendor::{AccountSettings, Configured, SessionWorkspaces, Unread};
use crate::services::workspace::{session_directory, session_limits};

pub(super) fn model(dir: &Path) -> Workspaces {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let paths = Paths::resolve(None, &dir.join("home"), &dir.join("data"), &dir.join("run")).unwrap();
    Workspaces::new(paths, &dir.join("home"), clock, ids, Arc::new(|_: &str| {}))
}

/// The reads of a workspace: what they found last, and whether they get no answer at all.
#[derive(Default)]
pub(super) struct Reads {
    pub(super) hang: AtomicBool,
    /// How many reads of a workspace were asked for.
    pub(super) asked: AtomicUsize,
    seen: Mutex<HashMap<String, Arc<Workspace>>>,
}

pub(super) struct Spaces {
    pub(super) vendor: Arc<Vendor>,
    pub(super) model: Arc<Workspaces>,
    pub(super) store: Arc<Store>,
}

impl Spaces {
    async fn read<T: Send + 'static>(
        self: Arc<Self>,
        read: impl FnOnce(&Workspaces, &Connection) -> Result<T> + Send + 'static,
    ) -> std::result::Result<T, Unread> {
        let model = Arc::clone(&self.model);
        let read = self.store.call(move |conn| Ok(read(&model, conn))).await.unwrap_or_else(|_| Err(Error::unreached()));
        Ok(read?)
    }
}

impl SessionWorkspaces for Spaces {
    fn directory(self: Arc<Self>, id: String, root: String) -> BoxFuture<'static, std::result::Result<(PathBuf, String), Unread>> {
        self.vendor.directories.fetch_add(1, Ordering::SeqCst);
        if self.vendor.directory_late.swap(false, Ordering::SeqCst) {
            return async { Err(Unread::Late) }.boxed();
        }
        self.read(move |model, conn| session_directory(model, conn, &id, &root)).boxed()
    }

    fn checkout(self: Arc<Self>, _id: String, dir: PathBuf) -> BoxFuture<'static, Checkout> {
        let checkout = read_git_checkout(&dir);
        async move { checkout }.boxed()
    }

    fn workspace(self: Arc<Self>, id: String) -> BoxFuture<'static, std::result::Result<Workspace, Unread>> {
        self.vendor.reads.asked.fetch_add(1, Ordering::SeqCst);
        if self.vendor.reads.hang.load(Ordering::SeqCst) {
            return std::future::pending().boxed();
        }
        let vendor = Arc::clone(&self.vendor);
        let read = self.read(move |model, conn| model.get(conn, &id));
        async move {
            let found = read.await?;
            vendor.reads.seen.lock().unwrap().insert(found.id.clone(), Arc::new(found.clone()));
            Ok(found)
        }
        .boxed()
    }

    fn seen(&self, id: &str) -> Option<Arc<Workspace>> {
        self.vendor.reads.seen.lock().unwrap().get(id).cloned()
    }

    fn session_limits(self: Arc<Self>) -> BoxFuture<'static, Result<(i64, i64)>> {
        let limits = session_limits(&self.model);
        async move { limits }.boxed()
    }
}

impl AccountSettings for Spaces {
    fn configured(self: Arc<Self>) -> BoxFuture<'static, std::result::Result<Configured, Unread>> {
        self.vendor.settings_reads.fetch_add(1, Ordering::SeqCst);
        async move {
            self.vendor.settings_gate.pass().await;
            let (enabled, claude) = self.vendor.configured.lock().unwrap().clone();
            Ok(Configured { enabled, claude })
        }
        .boxed()
    }
}
