//! Whether the system takes a file as a program. [`std::os::unix::process::CommandExt::exec`] is
//! `execvp`, which hands a file that the kernel refuses with `ENOEXEC` to `/bin/sh`: an empty file
//! then ends well and a text file runs as a shell script. On macOS `posix_spawnp`, a direct spawn
//! there, does the same. Neither `std` nor `rustix` has a safe `exec` without that, so the launcher
//! refuses such a file itself.
//!
//! The process host asks this too, before any spawn: a `systemd-run` scope starts the program, and
//! what that makes of one that cannot run reads as the program's answer. So an interpreter that is
//! missing is reported here as well.
//!
//! What cannot be opened or read is left to `exec`: the shell cannot read it either.
//!
//! Stricter than the kernels: on Linux a format that only `binfmt_misc` knows is refused, an ELF of
//! another machine that it would emulate among them; on macOS a universal binary with a part for
//! this machine that is no program.
//!
//! The rules of both systems are compiled on each, so that both are tested where CI runs.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use rustix::io::Errno;

mod elf;
mod macho;

/// Whose rules a file is read by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kernel {
    Linux,
    Xnu,
}

const THIS: Kernel = if cfg!(target_os = "macos") { Kernel::Xnu } else { Kernel::Linux };

/// The interpreters of interpreters that Linux follows. Past them it gives up by itself. XNU follows
/// none: an interpreter there is a binary.
const DEPTH: u8 = 4;

impl Kernel {
    /// How much of a file the kernel reads to learn what it is.
    const fn start(self) -> u64 {
        match self {
            Self::Linux => 256,
            Self::Xnu => 512,
        }
    }

    /// The interpreter that `script`, what follows `#!` in the start of a file, names. `None` when
    /// the kernel would answer `ENOEXEC`. `whole` says that the start holds all of the file.
    fn interpreter(self, script: &[u8], whole: bool) -> Option<&[u8]> {
        // A `#` also ends the line on macOS, and there the line has to end.
        let end = script.iter().position(|byte| *byte == b'\n' || (self == Self::Xnu && *byte == b'#'));
        if end.is_none() && self == Self::Xnu {
            return None;
        }
        let line = &script[..end.unwrap_or(script.len())];
        // The path ends at a blank or a NUL, which is also what follows a short file.
        let mut words = line.split(|byte| matches!(byte, b' ' | b'\t' | b'\0')).skip_while(|word| word.is_empty());
        let interpreter = words.next()?;
        // A path that runs to the end of a full read may go on: Linux takes it for cut off.
        let cut = !whole && end.is_none() && words.next().is_none();
        (!cut).then_some(interpreter)
    }
}

/// Whether `program`, a path, is one for a child that runs in `cwd` (that of this process when
/// `None`): `ENOEXEC` for a file that would be given to the shell, and what `exec` answers for an
/// interpreter that cannot be run. It reads files.
pub fn check(program: &Path, cwd: Option<&Path>) -> io::Result<()> {
    check_as(THIS, program, cwd)
}

fn check_as(kernel: Kernel, program: &Path, cwd: Option<&Path>) -> io::Result<()> {
    // A name without a slash is one `execvp` searches `PATH` for. Every child is named by a path.
    if !program.as_os_str().as_bytes().contains(&b'/') {
        return Err(Errno::NOENT.into());
    }
    follow(kernel, program, cwd, 0)
}

fn follow(kernel: Kernel, program: &Path, cwd: Option<&Path>, depth: u8) -> io::Result<()> {
    let metadata = program.metadata()?;
    // Asked before the file is opened: opening a pipe would wait for its writer.
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err(Errno::ACCESS.into());
    }
    let Ok(file) = File::open(program) else { return Ok(()) };
    let mut start = Vec::new();
    if (&file).take(kernel.start()).read_to_end(&mut start).is_err() {
        return Ok(());
    }
    if let Some(script) = start.strip_prefix(b"#!") {
        if kernel == Kernel::Xnu && depth > 0 {
            return Err(Errno::NOEXEC.into());
        }
        let whole = (start.len() as u64) < kernel.start();
        let Some(interpreter) = kernel.interpreter(script, whole) else { return Err(Errno::NOEXEC.into()) };
        if depth == DEPTH {
            return Ok(());
        }
        let interpreter = Path::new(OsStr::from_bytes(interpreter));
        let from_cwd = cwd.map_or_else(|| interpreter.to_path_buf(), |cwd| cwd.join(interpreter));
        return follow(kernel, &from_cwd, cwd, depth + 1);
    }
    let binary = match kernel {
        Kernel::Linux => elf::program(&start, metadata.len()),
        Kernel::Xnu => macho::program(&file, &start),
    };
    if binary {
        Ok(())
    } else {
        Err(Errno::NOEXEC.into())
    }
}

#[cfg(test)]
#[path = "../tests/image.rs"]
mod tests;
