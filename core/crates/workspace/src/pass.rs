//! How a directory that is only passed through is opened: without asking to read it, so that a
//! root below a directory that can be searched and not listed still works. Go opens a root by its
//! path, which asks for no more.

use rustix::fs::OFlags;

#[cfg(any(target_os = "linux", target_os = "android"))]
const SEARCH: OFlags = OFlags::PATH;
/// macOS has no `O_PATH`. Its `O_SEARCH` is this `O_EXEC` bit with `O_DIRECTORY`; `rustix` does not
/// name it.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const SEARCH: OFlags = OFlags::from_bits_retain(0x4000_0000);

/// The flags that open a directory only to walk through it, on each system the core runs on.
pub const PASS_FLAGS: OFlags = SEARCH.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);
