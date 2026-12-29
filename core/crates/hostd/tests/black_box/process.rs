//! The host's life as an app starts it, and the way back to the database it found.

use std::fs;
use std::time::{Duration, Instant};

use rustix::process::getsid;

use crate::support::Home;

#[test]
fn a_host_the_app_started_leads_its_own_session_and_stops_when_nobody_is_left() {
    let home = Home::new();
    let plain = home.serve();
    assert_ne!(getsid(Some(plain.proc.pid())).unwrap(), plain.proc.pid());
    plain.stop();

    let mut host = home.serve_in(home.command(&["serve", "--app-idle-grace"]), &home.data());
    assert_eq!(getsid(Some(host.proc.pid())).unwrap(), host.proc.pid());
    let client = host.client(fugue_proto::generated::fugue::host::v1::ClientKind::CLIENT_KIND_APP_BACKGROUND);
    let left = Instant::now();
    drop(client);
    // The grace is the real one: the command line cannot shorten it.
    assert_eq!(host.proc.exit_code(), 0, "{}", host.proc.stderr());
    assert!(left.elapsed() >= Duration::from_secs(10), "it left after {:?}", left.elapsed());
    assert!(!home.data().join("host.json").exists());
}

/// The first word of each line of the list of backups.
fn listed(home: &Home) -> Vec<String> {
    let mut proc = home.run(home.command(&["restore-backup"]));
    assert_eq!(proc.exit_code(), 0, "{}", proc.stderr());
    proc.stdout().lines().filter_map(|line| line.split(' ').next()).map(str::to_owned).collect()
}

fn restore(home: &Home, name: &str) -> (i32, String) {
    let mut proc = home.run(home.command(&["restore-backup", name]));
    (proc.exit_code(), proc.stdout())
}

#[test]
fn the_database_another_host_wrote_is_copied_and_can_be_put_back() {
    let home = Home::new();
    home.serve().stop();
    assert!(listed(&home).is_empty(), "a new database was copied");
    // Without the record of its hosts, the database is one that the Go host wrote last.
    fs::remove_file(home.data().join("backups/rust-hosts")).unwrap();

    let host = home.serve();
    for line in ["copying the database before the first start, ", "the database is copied"] {
        assert!(host.proc.stderr().contains(line), "{line:?} is not said: {}", host.proc.stderr());
    }
    let names = listed(&home);
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].starts_with("pre-rust-000001-"), "{names:?}");
    assert_eq!(restore(&home, &names[0]).0, 8, "a restore ran under a serving host");
    host.stop();

    let (code, said) = restore(&home, &names[0]);
    assert_eq!(code, 0, "{said}");
    let kept = said.split("put it back with: fugue-hostd restore-backup ").nth(1).unwrap().trim().to_owned();
    assert!(kept.starts_with("replaced-"), "{said}");
    assert_eq!(restore(&home, &kept).0, 0);
    assert_eq!(restore(&home, "pre-rust-nothing").0, 2);
}
