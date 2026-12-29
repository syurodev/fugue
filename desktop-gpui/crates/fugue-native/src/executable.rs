//! Finding and vetting the `fugue` host binary before it is run, ported from `desktop/src/main/hostExecutable.ts`
//! (which mirrors `ui/internal/hostconn/executable_unix.go`). There is no PATH fallback. The binary and its
//! directory must be real (no links), owned by the user or root, and not writable by others; every ancestor
//! must be owned by the user or root and not writable by others unless it has the sticky bit. A group-write bit
//! counts as safe only on the user's own private group (FUG-161: its member list is empty or names only the user).

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::error::StartError;
use super::private::{uid, S_IFDIR, S_IFLNK, S_IFMT, S_IFREG};

const MODE_STICKY: u32 = 0o1000;
/// macOS `/Applications` is root:admin 0775 without a sticky bit; admin members can become root, so a root-owned
/// directory of that group is as trusted as a root-owned one. Only ancestors get this.
const DARWIN_ADMIN_GID: u32 = 80;

/// A developer's choice of the host to start: unset, empty or `rust` for `fugue-hostd`; `go` for `fugue`, which
/// the contract tests keep. A host that already runs is used whatever its kind.
pub const HOST_IMPL_ENV: &str = "SYNX_FUGUE_HOST_IMPL";

/// The file name of the host to start, from the value of [`HOST_IMPL_ENV`].
pub fn host_name(choice: Option<&OsStr>) -> Result<&'static str, StartError> {
    match choice.map(OsStr::to_str) {
        None | Some(Some("" | "rust")) => Ok("fugue-hostd"),
        Some(Some("go")) => Ok("fugue"),
        // Not the default in its place: a developer who mistypes would not know which one ran.
        Some(_) => Err(StartError::Spawn(format!("{HOST_IMPL_ENV} must be go or rust"))),
    }
}

/// Whether the value of [`HOST_IMPL_ENV`] means the Rust host.
pub fn chooses_rust(choice: Option<&OsStr>) -> bool {
    host_name(choice) == Ok("fugue-hostd")
}

/// Where the app lives, so the host can be found without asking PATH.
pub struct HostLocation<'a> {
    /// The directory of the running executable.
    pub exe_dir: &'a Path,
    /// The file name of the host ([`host_name`]).
    pub name: &'a str,
    /// The repository's `bin/<name>`, used only by a cargo-built dev run.
    pub dev_binary: Option<&'a Path>,
}

/// A packaged app carries the host next to its executable. A cargo dev run (its executable sits in a cargo
/// `release` or `debug` directory) uses the one in the repository's `bin`, where `task run` builds `fugue-hostd`.
pub fn resolve_host_binary(location: &HostLocation<'_>) -> PathBuf {
    let sibling = location.exe_dir.join(location.name);
    let cargo_dir = matches!(location.exe_dir.file_name().and_then(|n| n.to_str()), Some("release" | "debug"));
    match location.dev_binary {
        Some(dev) if cargo_dir && !sibling.exists() => dev.to_path_buf(),
        _ => sibling,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

/// What the check needs from the machine; tests give it a made-up one.
pub trait TrustEnv {
    fn supported(&self) -> bool;
    fn uid(&self) -> u32;
    fn darwin(&self) -> bool;
    /// The user's own private group, when there is one.
    fn trusted_group(&self) -> Option<u32>;
    fn lstat(&self, path: &Path) -> io::Result<FileStat>;
    fn realpath(&self, path: &Path) -> io::Result<PathBuf>;
}

pub struct RealEnv;

impl TrustEnv for RealEnv {
    fn supported(&self) -> bool {
        cfg!(any(target_os = "linux", target_os = "macos"))
    }
    fn uid(&self) -> u32 {
        uid()
    }
    fn darwin(&self) -> bool {
        cfg!(target_os = "macos")
    }
    fn trusted_group(&self) -> Option<u32> {
        let passwd = fs::read_to_string("/etc/passwd").ok()?;
        let group = fs::read_to_string("/etc/group").ok()?;
        let user = username_from_passwd(&passwd, uid())?;
        trusted_group_from(&group, &user, rustix::process::getgid().as_raw())
    }
    fn lstat(&self, path: &Path) -> io::Result<FileStat> {
        let m = fs::symlink_metadata(path)?;
        Ok(FileStat { uid: m.uid(), gid: m.gid(), mode: m.mode() })
    }
    fn realpath(&self, path: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(path)
    }
}

/// The user name of `uid` from `/etc/passwd` text.
pub fn username_from_passwd(text: &str, uid: u32) -> Option<String> {
    text.lines().filter(|l| !l.starts_with('#')).find_map(|line| {
        let mut f = line.split(':');
        let name = f.next()?;
        let _password = f.next()?;
        (f.next()?.parse::<u32>().ok()? == uid).then(|| name.to_owned())
    })
}

/// The user's primary gid when it is the user's own private group, else `None`. A group qualifies when its name is
/// the user name, its gid is `gid`, and its member list is empty or names only the user (`alice:x:1000:` and
/// `alice:x:1000:alice`; Ubuntu `adduser` writes the second). Any other member disqualifies it, as does a shared
/// primary group such as macOS `staff`: group-writable would then mean writable by someone else.
pub fn trusted_group_from(group_file: &str, user: &str, gid: u32) -> Option<u32> {
    group_file.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).find_map(|line| {
        let mut f = line.split(':');
        let (name, _pw, gid_text, members) = (f.next()?, f.next()?, f.next()?, f.next().unwrap_or(""));
        if name != user || gid_text.parse::<u32>().ok()? != gid {
            return None;
        }
        let others = members.split(',').map(str::trim).filter(|m| !m.is_empty() && *m != user).count();
        (others == 0).then_some(gid)
    })
}

fn writable_by_others(mode: u32, file_gid: u32, trusted: Option<u32>) -> bool {
    let perm = mode & 0o777;
    perm & 0o002 != 0 || (perm & 0o020 != 0 && Some(file_gid) != trusted)
}

fn unsafe_exe(text: String) -> StartError {
    StartError::UnsafeExecutable(text)
}

fn validate_ancestors(dir: &Path, env: &dyn TrustEnv, trusted: Option<u32>) -> Result<(), StartError> {
    let real = env.realpath(dir).map_err(|_| unsafe_exe(format!("cannot resolve {}", dir.display())))?;
    let mut current = real.parent().map(Path::to_path_buf);
    while let Some(parent) = current {
        let st = env.lstat(&parent).map_err(|_| unsafe_exe(format!("cannot inspect {}", parent.display())))?;
        if st.mode & S_IFMT != S_IFDIR || (st.uid != env.uid() && st.uid != 0) {
            return Err(unsafe_exe(format!("unsafe ancestor: {}", parent.display())));
        }
        let admin = env.darwin() && st.uid == 0 && st.gid == DARWIN_ADMIN_GID;
        let group = if admin { Some(st.gid) } else { trusted };
        if writable_by_others(st.mode, st.gid, group) && st.mode & MODE_STICKY == 0 {
            return Err(unsafe_exe(format!("writable ancestor without sticky bit: {}", parent.display())));
        }
        current = parent.parent().map(Path::to_path_buf);
    }
    Ok(())
}

fn validate_entries(host: &Path, env: &dyn TrustEnv, trusted: Option<u32>) -> Result<(), StartError> {
    let dir = host.parent().ok_or_else(|| unsafe_exe("the host path has no directory".into()))?;
    for target in [dir, host] {
        let st = env.lstat(target).map_err(|e| unsafe_exe(format!("{} ({})", target.display(), e.kind())))?;
        let kind = st.mode & S_IFMT;
        if kind == S_IFLNK || (st.uid != env.uid() && st.uid != 0) {
            return Err(unsafe_exe(format!("unsafe metadata: {}", target.display())));
        }
        if target == host && (kind != S_IFREG || st.mode & 0o100 == 0) {
            return Err(unsafe_exe(format!("not a user-executable regular file: {}", host.display())));
        }
        if target != host && kind != S_IFDIR {
            return Err(unsafe_exe(format!("not a directory: {}", dir.display())));
        }
        if writable_by_others(st.mode, st.gid, trusted) {
            return Err(unsafe_exe(format!("writable by others: run chmod 755 {} {}", dir.display(), host.display())));
        }
    }
    Ok(())
}

pub(crate) fn validate_with(host: &Path, env: &dyn TrustEnv) -> Result<(), StartError> {
    if !env.supported() {
        return Err(unsafe_exe("this platform cannot launch the host".into()));
    }
    if !host.is_absolute() {
        return Err(unsafe_exe("the host path is not absolute".into()));
    }
    // Asked first: a program that was never built is not one that is unsafe to run.
    if env.lstat(host).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Err(StartError::MissingExecutable(host.to_path_buf()));
    }
    let trusted = env.trusted_group();
    validate_ancestors(host.parent().unwrap_or(host), env, trusted)?;
    validate_entries(host, env, trusted)
}

/// Whether `host` and its directories are trusted to run.
pub fn validate_executable(host: &Path) -> Result<(), StartError> {
    validate_with(host, &RealEnv)
}

#[cfg(test)]
#[path = "executable_tests.rs"]
mod tests;
