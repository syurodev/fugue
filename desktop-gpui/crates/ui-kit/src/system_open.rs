//! Handing a path to the operating system (FUG-452): reveal it in the file manager, or open it with its default
//! application. Modules never call `cx.reveal_path` or `cx.open_with_system` directly. Links are not paths and
//! do not come here: each keeps its own check before `cx.open_url`.
//!
//! Paths may come from a transcript or an agent, so they are untrusted. No shell is involved: gpui 0.3.0 runs
//! `xdg-open <path>` on Linux and `open -- <path>` on macOS, and reveals through the desktop portal (falling back
//! to `xdg-open` on the parent folder) or `NSWorkspace`.
//!
//! Opening can run a program (.desktop, .sh, .app, .command, an executable). The client cannot tell whether a
//! file is safe and does not try: `open_approved` takes only a `HostApproval`, the host's "open" for that path
//! (the local file open decision, FUG-459). Everything else is `reveal`, which starts nothing. Neither reports
//! a failure: gpui gives none. Paths are never logged.

use std::path::{Component, Path, PathBuf};

use gpui::App;

/// The words of what can be done with a file, the same wherever it is offered.
pub const COPY_PATH: &str = "Copy path";
pub const OPEN_WITH_DEFAULT: &str = "Open with default app";
pub const SHOW_IN_FILES: &str = if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Files" };

/// The most a path may be, as in the Electron app.
const MAX_PATH_BYTES: usize = 4096;

/// A path that can be handed to the system as one argument: absolute, UTF-8 (gpui's macOS reveal loses any
/// other), at most 4096 bytes, no control character, no `..` and no leading `//`. So it is never read as an
/// option or a URL. This says nothing about what the file is. It has no `Debug` on purpose.
#[derive(Clone, PartialEq, Eq)]
pub struct LocalPath(PathBuf);

impl LocalPath {
    pub fn new(path: impl AsRef<Path>) -> Option<Self> {
        let path = path.as_ref();
        let text = path.to_str()?;
        let fine = path.is_absolute()
            && text.len() <= MAX_PATH_BYTES
            && !text.starts_with("//")
            && !text.chars().any(char::is_control)
            && !path.components().any(|part| part == Component::ParentDir);
        fine.then(|| Self(path.to_owned()))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// The host said that this very path may be opened with its default application. It is used up by the open, so
/// one decision opens one time. It has no `Debug` and no `Clone` on purpose.
pub struct HostApproval(LocalPath);

impl HostApproval {
    /// Call this only with the path of a host answer that says "open". The client's own reading of a name or
    /// an extension is not an answer.
    pub fn host_said_open(path: LocalPath) -> Self {
        Self(path)
    }
}

/// Shows the path selected in the file manager. Nothing is run, whatever the file is.
pub fn reveal(path: &LocalPath, cx: &App) {
    cx.reveal_path(path.as_path());
}

/// Opens the path the host approved with the system's default application.
pub fn open_approved(approval: HostApproval, cx: &App) {
    cx.open_with_system(approval.0.as_path());
}

#[cfg(test)]
mod tests {
    use super::LocalPath;

    #[test]
    fn only_a_plain_absolute_path_is_handed_to_the_system() {
        for ok in ["/", "/home/a/b.txt", "/tmp/-rf", "/tmp/a b/c.desktop", "/tmp/Việt", "/tmp/a..b"] {
            assert!(LocalPath::new(ok).is_some(), "{ok:?}");
        }
        for bad in [
            "",
            "a.txt",
            "./a",
            "-a",
            "--help",
            "https://a.test/x",
            "file:///etc/passwd",
            "~/a",
            "//host/share",
            "/a/../b",
            "/a\0b",
            "/a\nb",
        ] {
            assert!(LocalPath::new(bad).is_none(), "{bad:?}");
        }
        assert!(LocalPath::new(format!("/{}", "a".repeat(super::MAX_PATH_BYTES))).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_is_refused() {
        use std::os::unix::ffi::OsStrExt as _;
        assert!(LocalPath::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff")).is_none());
    }
}
