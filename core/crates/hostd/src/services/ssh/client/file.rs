//! The files a connection reads (SSH-11): a private key and `known_hosts`. Nothing is written.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use fugue_memory::is_print;
use fugue_platform::errcode::{Code, Error};
use rustix::fs::{Mode, OFlags};
use zeroize::Zeroizing;

/// The largest private key file.
const MAX_KEY_FILE_BYTES: u64 = 64 * 1024;

/// An open regular file within its size limit.
#[derive(Debug)]
pub(super) struct Confined {
    pub(super) file: File,
    length: u64,
    mode: u32,
}

fn invalid(message: &str) -> Error {
    Error::new(Code::SSHKeyFileInvalid, message)
}

/// The file name alone, without what cannot be shown.
fn base_name(path: &Path) -> String {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    name.chars().filter(|c| is_print(*c)).collect()
}

/// Opens a regular file of at most `limit` bytes. `O_NONBLOCK`, so that a FIFO at the path cannot
/// block the host; type and size are those of the open descriptor, so nothing can be swapped in
/// between.
pub(super) fn open_confined(path: &Path, limit: u64) -> Result<Confined, Error> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = match rustix::fs::open(path, flags, Mode::empty()) {
        Ok(file) => File::from(file),
        Err(rustix::io::Errno::NOENT) => {
            return Err(Error::new(Code::SSHKeyFileNotFound, format!("key file not found: {}", base_name(path))));
        }
        Err(_) => return Err(invalid("the key file cannot be opened")),
    };
    let regular = file.metadata().ok().filter(std::fs::Metadata::is_file);
    let found = regular.ok_or_else(|| invalid("the key file is not a regular file"))?;
    if found.len() > limit {
        return Err(invalid("the key file is too large"));
    }
    Ok(Confined { length: found.len(), mode: found.permissions().mode(), file })
}

/// A stored key path: absolute, or under `~/`.
fn expand(path: &str, home: &str) -> Result<PathBuf, Error> {
    let joined = match path.strip_prefix("~/") {
        Some(_) if home.is_empty() => return Err(invalid("the key file path cannot be resolved")),
        Some(rest) => format!("{home}/{rest}"),
        None if path.starts_with('/') => path.to_owned(),
        None => return Err(invalid("the key file path is not absolute")),
    };
    Ok(PathBuf::from(crate::services::workspace::go_clean(&joined)))
}

/// The bytes of a key file, wiped when dropped, and whether group or others have access to it.
/// They are read into one buffer, so that no copy stays behind a growing one.
pub(super) fn read_key(path: &str, home: &Path) -> Result<(Zeroizing<Vec<u8>>, bool), Error> {
    let path = expand(path, home.to_str().unwrap_or_default())?;
    let mut confined = open_confined(&path, MAX_KEY_FILE_BYTES)?;
    let expected = usize::try_from(confined.length).map_err(|_| invalid("the key file is too large"))?;
    let mut buffer = Zeroizing::new(vec![0; expected + 1]);
    let mut filled = 0;
    while filled < buffer.len() {
        match confined.file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(invalid("the key file cannot be read")),
        }
    }
    if filled > expected {
        return Err(invalid("the key file changed while it was read"));
    }
    buffer.truncate(filled);
    Ok((buffer, confined.mode & 0o077 != 0))
}
