//! Confined reads of TLS certificate, key and CA files (port of Go's `tlsconfig.go`).
//! Every file must be a regular file of at most 1 MiB, opened non-blocking and checked via `fstat`
//! on the open descriptor, read fresh on every attempt, and returned in a `Zeroizing` buffer.

use std::io::Read;
use std::path::{Path, PathBuf};

use fugue_platform::errcode::{Code, Error};
use rustix::fs::{self, FileType, Mode, OFlags};
use rustix::io::Errno;
use unicode_general_category::{get_general_category, GeneralCategory};
use zeroize::Zeroizing;

/// Maximum size of a certificate, key or CA file (database.mdx §14).
pub(crate) const MAX_FILE_BYTES: u64 = 1024 * 1024;

pub(crate) fn file_invalid(msg: impl Into<String>) -> Error {
    Error::new(Code::DatabaseFileInvalid, msg)
}

/// Expands a stored path: absolute, or `~/` relative to `home`.
pub(crate) fn expand_path(path: &str, home: &Path) -> Result<PathBuf, Error> {
    if let Some(rest) = path.strip_prefix("~/") {
        if home.as_os_str().is_empty() {
            return Err(file_invalid("the file path cannot be resolved"));
        }
        return Ok(home.join(rest));
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return Ok(p.to_path_buf());
    }
    Err(file_invalid("the file path is not absolute"))
}

/// Base file name only, stripped of control and format (bidi) characters.
fn safe_base(path: &Path) -> String {
    let base = path.file_name().map(|s| s.to_string_lossy()).unwrap_or_default();
    base.chars().filter(|&c| !c.is_control() && get_general_category(c) != GeneralCategory::Format).collect()
}

/// Opens `path` non-blocking, verifies it is a regular file `<= 1 MiB` on the open descriptor, and
/// reads its exact bytes into a `Zeroizing` buffer. Never returns full paths or file contents.
pub(crate) fn read_confined(path: &Path) -> Result<Zeroizing<Vec<u8>>, Error> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match fs::open(path, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Err(file_invalid(format!("a certificate or key file was not found: {}", safe_base(path)))),
        Err(_) => return Err(file_invalid("a certificate or key file cannot be opened")),
    };
    let stat = fs::fstat(&fd).map_err(|_| file_invalid("a certificate or key file cannot be inspected"))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(file_invalid("a certificate or key path is not a regular file"));
    }
    let size = u64::try_from(stat.st_size).map_err(|_| file_invalid("a certificate or key file cannot be inspected"))?;
    if size > MAX_FILE_BYTES {
        return Err(file_invalid("a certificate or key file is larger than 1 MiB"));
    }
    let expected = usize::try_from(size).map_err(|_| file_invalid("a certificate or key file is larger than 1 MiB"))?;
    let mut file = std::fs::File::from(fd);
    let mut buf = Zeroizing::new(vec![0u8; expected + 1]);
    let mut total = 0usize;
    loop {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                if total == buf.len() {
                    return Err(file_invalid("a certificate or key file changed while it was read"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(file_invalid("a certificate or key file cannot be read")),
        }
    }
    buf.truncate(total);
    Ok(buf)
}
