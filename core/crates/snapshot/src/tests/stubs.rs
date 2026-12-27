//! A git that stands in for the real one for some arguments, and the signals it gives.

#![allow(clippy::disallowed_methods)]

use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_transcript::TurnDiffFile;

use super::{script, Fixture};
use crate::git::Availability;
use crate::limits::Limits;
use crate::store::Config;
use crate::turns::TurnEnd;

pub(super) fn real() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file()).unwrap()
}

/// A git that runs `body`, a `case` arm over the directory it starts in and its arguments, and
/// then the real one. `$T` is the fixture's temporary directory and `$G` the git directory.
pub(super) async fn config(fx: &Fixture, limits: Limits, arms: &str) -> Config {
    let program = fx.temp.0.join("git");
    let body = format!(
        "T='{}'\nG=\"${{1#--git-dir=}}\"\ncase \"$(pwd -P) $*\" in\n{arms}\nesac\nexec '{}' \"$@\"",
        fx.temp.0.display(),
        real().display()
    );
    script(&program, &body);
    let mut config = fx.config(limits).await;
    config.git = Availability::at(program);
    config
}

pub(super) fn mkfifo(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
}

/// A FIFO a script writes a line to when it got somewhere.
pub(super) struct Signal(Arc<std::fs::File>);

impl Signal {
    pub(super) fn new(path: &Path) -> Self {
        mkfifo(path);
        // Open both ways: no writer waits for a reader, and the reader never meets an end.
        Self(Arc::new(std::fs::OpenOptions::new().read(true).write(true).open(path).unwrap()))
    }

    /// Waits for `count` lines. The read has a thread of its own, not one of the runtime: a test
    /// that fails meanwhile still ends.
    pub(super) async fn wait(&self, count: usize) {
        let file = Arc::clone(&self.0);
        let (got, told) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(&*file);
            for _ in 0..count {
                reader.read_line(&mut String::new()).unwrap();
            }
            got.send(()).ok();
        });
        let told = tokio::time::timeout(Duration::from_secs(30), told).await;
        assert!(matches!(told, Ok(Ok(()))), "the script did not get there");
    }
}

pub(super) fn files(end: &TurnEnd) -> Vec<String> {
    let one = |f: &TurnDiffFile| f.path.clone();
    end.content.iter().flat_map(|c| c.files.iter().map(one)).collect()
}

/// An AWS key, built here so the source holds nothing that reads as one.
pub(super) fn key() -> String {
    format!("AKIA{}QXJ7MNBVCXZQ", "Z".repeat(4))
}
