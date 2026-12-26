//! Whether Linux takes a file as a program. [`std::os::unix::process::CommandExt::exec`] is
//! `execvp`, which hands a file that the kernel refuses with `ENOEXEC` to `/bin/sh`: an empty file
//! then ends well and a text file runs as a shell script. A direct spawn refuses both, and neither
//! `std` nor `rustix` has a safe `exec` without that, so the launcher refuses such a file itself.
//!
//! What cannot be opened or read is left to `exec`. Stricter than the kernel: a format that only
//! `binfmt_misc` knows is refused, an ELF of another machine that it would emulate among them.

use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::io::Errno;

/// How much of a file the kernel reads to learn what it is.
const START: u64 = 256;

/// The interpreters of interpreters that are followed. Past them the kernel gives up by itself.
const DEPTH: u8 = 4;

/// The ELF class and machine of this architecture and of its 32 bit one. Empty takes any.
const MACHINES: &[(u8, u64)] = if cfg!(target_arch = "x86_64") {
    &[(2, 62), (1, 3)]
} else if cfg!(target_arch = "aarch64") {
    &[(2, 183), (1, 40)]
} else {
    &[]
};

/// `ENOEXEC` for a file that `execvp` would give to the shell.
pub(super) fn check(program: &Path) -> io::Result<()> {
    // A name without a slash is one `execvp` searches `PATH` for. Every child is named by a path.
    if !program.as_os_str().as_bytes().contains(&b'/') {
        return Err(Errno::NOENT.into());
    }
    follow(program, 0)
}

fn follow(program: &Path, depth: u8) -> io::Result<()> {
    // Opening a pipe would wait for its writer; what is not a file `exec` refuses by itself.
    let Some(metadata) = program.metadata().ok().filter(Metadata::is_file) else { return Ok(()) };
    let mut start = Vec::new();
    if File::open(program).and_then(|file| file.take(START).read_to_end(&mut start)).is_err() {
        return Ok(());
    }
    if let Some(script) = start.strip_prefix(b"#!") {
        let line = script.split(|byte| *byte == b'\n').next().unwrap_or_default();
        return match line.split(|byte| matches!(byte, b' ' | b'\t')).find(|word| !word.is_empty()) {
            Some(interpreter) if depth < DEPTH => follow(Path::new(OsStr::from_bytes(interpreter)), depth + 1),
            Some(_) => Ok(()),
            None => Err(Errno::NOEXEC.into()),
        };
    }
    if elf(&start, metadata.len()) == Some(true) {
        Ok(())
    } else {
        Err(Errno::NOEXEC.into())
    }
}

/// The unsigned number of `size` bytes at `at`, in the byte order of this machine.
fn number(start: &[u8], at: usize, size: usize) -> Option<u64> {
    let bytes = start.get(at..at + size)?;
    let mut all = [0; 8];
    let into = if cfg!(target_endian = "little") { 0 } else { all.len() - size };
    all[into..into + size].copy_from_slice(bytes);
    Some(u64::from_ne_bytes(all))
}

/// Whether the header is of a program of this machine whose program headers are in the file, which
/// is what the kernel asks before it answers `ENOEXEC`.
fn elf(start: &[u8], length: u64) -> Option<bool> {
    if !start.starts_with(b"\x7fELF") {
        return Some(false);
    }
    let class = *start.get(4)?;
    // Where the table of program headers is named, its entry size and count, and that size.
    let (table, entry_at, count_at, entry) = match class {
        2 => (number(start, 32, 8)?, 54, 56, 56),
        1 => (number(start, 28, 4)?, 42, 44, 32),
        _ => return Some(false),
    };
    let executable = matches!(number(start, 16, 2)?, 2 | 3);
    let machine = number(start, 18, 2)?;
    let count = number(start, count_at, 2)?;
    let size = count.checked_mul(entry)?;
    Some(
        executable
            && (MACHINES.is_empty() || MACHINES.contains(&(class, machine)))
            && number(start, entry_at, 2)? == entry
            && (1..=65_536).contains(&size)
            && table.checked_add(size)? <= length,
    )
}
