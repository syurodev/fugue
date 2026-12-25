//! Where the kernel interfaces and the launcher are. Tests point them at fake roots.

use std::path::{Path, PathBuf};

/// Overrides of the system paths; `None` means the system's own.
#[derive(Debug, Clone, Default)]
pub struct Paths {
    pub cgroup_root: Option<PathBuf>,
    pub proc_root: Option<PathBuf>,
    pub systemd_run: Option<PathBuf>,
}

impl Paths {
    pub(crate) fn cgroup_root(&self) -> &Path {
        self.cgroup_root.as_deref().unwrap_or(Path::new("/sys/fs/cgroup"))
    }

    pub(crate) fn proc_root(&self) -> &Path {
        self.proc_root.as_deref().unwrap_or(Path::new("/proc"))
    }

    pub(crate) fn systemd_run(&self) -> &Path {
        self.systemd_run.as_deref().unwrap_or(Path::new("systemd-run"))
    }

    /// Whether processes are read from a `/proc` tree and may be put in scopes: Linux, and any
    /// system given fake roots.
    pub(crate) fn uses_procfs(&self) -> bool {
        cfg!(target_os = "linux") || self.cgroup_root.is_some() || self.proc_root.is_some()
    }
}
