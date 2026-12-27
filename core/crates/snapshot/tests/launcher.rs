//! A git that cannot be run for a moment, through the launcher that the host starts it with. The
//! launcher is this program, as it is the host's own there, so there is no test harness.

#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::nofile;
use fugue_snapshot::{Availability, Config, HostEnv, Limits, Root, Store, Turns};

const LIMITED: &str = "limited";

fn main() -> ExitCode {
    if let Some(code) = nofile::launch(std::env::args_os().skip(1)) {
        return code;
    }
    // Run again under a soft limit that leaves something to raise, so that the launcher is used.
    if std::env::args().nth(1).as_deref() != Some(LIMITED) {
        let program = std::env::current_exe().unwrap();
        let again = Command::new("/bin/sh").args(["-c", "ulimit -Sn 200 && exec \"$0\" limited"]).arg(program).status().unwrap();
        return if again.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    assert!(nofile::raise_for_host().unwrap().is_some(), "the launcher is not in use");
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(git_is_missing_for_one_turn());
    ExitCode::SUCCESS
}

fn shadow(snapshots: &Path) -> PathBuf {
    let dirs = fs::read_dir(snapshots).unwrap().map(|entry| entry.unwrap().path());
    dirs.filter(|dir| dir.join("HEAD").is_file()).last().unwrap()
}

async fn git_is_missing_for_one_turn() {
    let temp = std::env::temp_dir().join(format!("fugue-snapshot-launch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp);
    fs::create_dir_all(temp.join("tree")).unwrap();
    fs::create_dir_all(temp.join("home")).unwrap();
    let temp = fs::canonicalize(temp).unwrap();
    let (tree, data, home) = (temp.join("tree"), temp.join("data"), temp.join("home"));
    fs::write(tree.join("a"), "1\n").unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let real = std::env::split_paths(&path).map(|dir| dir.join("git")).find(|git| git.is_file()).unwrap();
    let git = temp.join("git");
    std::os::unix::fs::symlink(real, &git).unwrap();

    let store = Store::new(Config {
        dir: data.join("snapshots"),
        git: Availability::at(&git),
        env: HostEnv { path, home: Some(home), xdg_config_home: None },
        limits: Limits::default(),
        protected: vec![data.clone()],
    });
    let ids = Arc::new(UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom)));
    let turns = Turns::new(store, ids, Arc::new(SystemClock));
    turns.warm(&[Root::single(&tree)]).await.unwrap();
    let marker = shadow(&data.join("snapshots")).join("kept-marker");
    fs::write(&marker, "").unwrap();

    fs::remove_file(&git).unwrap();
    assert!(turns.begin("s", &[Root::single(&tree)]).await.is_err(), "a turn was recorded with no git");
    assert!(marker.exists(), "a healthy shadow repository was given up");
    fs::remove_dir_all(&temp).unwrap();
}
