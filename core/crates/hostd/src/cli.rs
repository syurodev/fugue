//! The command line, which starts the way the Go host's does (`serve [--app-idle-grace]`), and the
//! exit codes its launcher reads.

use std::ffi::OsString;
use std::io::Write;

use fugue_platform::clock::rfc3339_utc;
use fugue_platform::errcode::{Code, Error};
use fugue_storage::{list_backups, restore_backup, restore_unfinished, Backup, DataDirLocked, SchemaUnsupported, BACKUPS_DIR};

pub(crate) const USAGE: &str = "usage:
  fugue-hostd serve [--app-idle-grace]
  fugue-hostd restore-backup [<name>]
  fugue-hostd --version";

pub(crate) const EXIT_USAGE: u8 = 2;
/// Another host holds the data directory. The desktop reads both codes.
const EXIT_DATA_DIR_IN_USE: u8 = 8;
const EXIT_SCHEMA_UNSUPPORTED: u8 = 9;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Serve { app_idle_grace: bool },
    RestoreBackup { name: Option<String> },
    Version,
}

/// The command of `args`, the program name left out; `None` for anything not in [`USAGE`].
pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Command> {
    let args: Vec<OsString> = args.into_iter().take(3).collect();
    let args: Vec<Option<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    Some(match args.as_slice() {
        [Some("serve")] => Command::Serve { app_idle_grace: false },
        [Some("serve"), Some("--app-idle-grace")] => Command::Serve { app_idle_grace: true },
        [Some("restore-backup")] => Command::RestoreBackup { name: None },
        [Some("restore-backup"), Some(name)] => Command::RestoreBackup { name: Some((*name).to_owned()) },
        [Some("--version")] => Command::Version,
        _ => return None,
    })
}

/// The exit code of a host that could not take its data directory.
pub(crate) fn startup_exit_code(err: &Error) -> u8 {
    match std::error::Error::source(err) {
        Some(cause) if cause.is::<DataDirLocked>() => EXIT_DATA_DIR_IN_USE,
        Some(cause) if cause.is::<SchemaUnsupported>() => EXIT_SCHEMA_UNSUPPORTED,
        _ => 1,
    }
}

/// Lists the backups of `data_dir`, or puts one back. Returns the exit code.
pub(crate) fn restore(data_dir: &std::path::Path, name: Option<&str>) -> u8 {
    let done = match name {
        None => listing(data_dir),
        Some(name) => restore_backup(data_dir, name).map(|replaced| restored(data_dir, name, replaced.as_deref())),
    };
    match done {
        Ok(said) => {
            if !said.is_empty() {
                let _ = writeln!(std::io::stdout(), "{said}");
            }
            0
        }
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "fugue-hostd: {err}");
            if err.code() == Code::NotFound {
                EXIT_USAGE
            } else {
                startup_exit_code(&err)
            }
        }
    }
}

/// The copies, one a line, and a word about a restore that did not end.
fn listing(data_dir: &std::path::Path) -> Result<String, Error> {
    let mut lines: Vec<String> = list_backups(data_dir)?.iter().map(listed).collect();
    if restore_unfinished(data_dir) {
        let word = "a restore has not ended, and what it was replacing is not listed yet: \
                    the next restore-backup <name> or start of fugue-hostd finishes or undoes it";
        lines.push(word.to_owned());
    }
    Ok(lines.join("\n"))
}

/// One line of the list: the name, when the copy was made and the size of its database.
fn listed(backup: &Backup) -> String {
    format!("{}  {}  {} MB", backup.name, rfc3339_utc(backup.made), backup.bytes.div_ceil(1 << 20))
}

/// What a restore says: what was put back, where the replaced database is and how to return to it.
fn restored(data_dir: &std::path::Path, name: &str, replaced: Option<&str>) -> String {
    let Some(kept) = replaced else { return format!("restored {name}") };
    let at = data_dir.join(BACKUPS_DIR).join(kept);
    format!("restored {name}\nthe database it replaced is in {}\nput it back with: fugue-hostd restore-backup {kept}", at.display())
}

#[cfg(test)]
#[path = "tests/cli.rs"]
mod tests;
