//! The Mach-O header and the table of a universal binary, as XNU reads them. It answers `ENOEXEC`
//! for every file without one of them, and for a Mach-O that is no executable, a library or an
//! object file. An executable of another machine gets another error, with no shell after it.

use std::fs::File;
use std::os::unix::fs::FileExt;

/// `MH_EXECUTE`, the one file type that is started.
const EXECUTE: u32 = 2;

/// The longest header: that of 64 bit.
const HEADER: usize = 32;

/// The magic of a universal binary, big-endian. XNU takes neither the 64 bit table nor this one
/// with its bytes swapped.
const UNIVERSAL: [u8; 4] = [0xca, 0xfe, 0xba, 0xbe];

/// The most parts read of a universal binary: the table then lies within the first read, and a Java
/// class file, which has the same magic and a version of 45 or more where the count is, is refused.
const PARTS: u32 = 25;

/// The processor types a universal binary must have a part for: those this machine starts, the
/// second one by translation.
pub(super) const RUNS: &[u32] = if cfg!(target_arch = "aarch64") { &[0x0100_000c, 0x0100_0007] } else { &[0x0100_0007] };

fn word(bytes: &[u8], at: usize, big: bool) -> Option<u32> {
    let bytes = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(if big { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) })
}

/// Whether `header` starts a whole Mach-O header of an executable, of 32 or 64 bit, in either byte
/// order.
fn executable(header: &[u8]) -> bool {
    let (big, length) = match header.get(..4) {
        Some([0xcf, 0xfa, 0xed, 0xfe]) => (false, HEADER),
        Some([0xce, 0xfa, 0xed, 0xfe]) => (false, 28),
        Some([0xfe, 0xed, 0xfa, 0xcf]) => (true, HEADER),
        Some([0xfe, 0xed, 0xfa, 0xce]) => (true, 28),
        _ => return false,
    };
    header.len() >= length && word(header, 12, big) == Some(EXECUTE)
}

/// Whether `file`, which starts with `start`, is a program: an executable, or a universal binary
/// whose parts for this machine are executables.
pub(super) fn program(file: &File, start: &[u8]) -> bool {
    if start.starts_with(&UNIVERSAL) {
        universal(file, start) == Some(true)
    } else {
        executable(start)
    }
}

fn universal(file: &File, start: &[u8]) -> Option<bool> {
    let parts = word(start, 4, true)?;
    if parts > PARTS {
        return Some(false);
    }
    let mut runs = false;
    for part in 0..usize::try_from(parts).ok()? {
        // Five words each: processor type and subtype, offset, size and alignment.
        let entry = 8 + part * 20;
        if !RUNS.contains(&word(start, entry, true)?) {
            continue;
        }
        let mut header = [0; HEADER];
        file.read_exact_at(&mut header, u64::from(word(start, entry + 8, true)?)).ok()?;
        if !executable(&header) {
            return Some(false);
        }
        runs = true;
    }
    Some(runs)
}
