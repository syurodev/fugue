//! The list of changes of a turn and the snapshot it starts from, across stops of the host.

use std::collections::BTreeMap;
use std::fs;
use std::time::{Duration, Instant};

use fugue_proto::generated::fugue::transcript::v1 as transcriptpb;
use fugue_proto::generated::fugue::workspace::v1 as workspacepb;

use crate::support::{until, Home};
use crate::vendor::{publish_socket, unlock, Rig, WORKSPACES};

/// Longer than the grace of a host the app started, which the command line cannot shorten.
const PAST_THE_GRACE: Duration = Duration::from_secs(11);

fn turn(rig: &mut Rig, home: &Home, command: &str) -> String {
    fs::write(home.path("repo/changed"), "one").unwrap();
    let id = rig.start();
    rig.send(&id, command, "edit the file").unwrap();
    until("the vendor has the prompt", || home.path("editing").exists());
    id
}

fn turn_diff(rig: &mut Rig, session: &str) -> transcriptpb::TranscriptEntry {
    let request = transcriptpb::TranscriptPageRequest { session_id: session.to_owned(), ..Default::default() };
    let page: transcriptpb::TranscriptPageResponse =
        rig.app.call("/fugue.transcript.v1.TranscriptService/TranscriptPage", &request).unwrap();
    let diff = page.entries.iter().find(|entry| entry.kind == transcriptpb::TranscriptKind::TRANSCRIPT_KIND_TURN_DIFF);
    diff.cloned().unwrap_or_else(|| panic!("the turn has no list of changes: {:?}", page.entries))
}

/// Ends a turn that changed a file, and holds what the host serves of the file as it was.
fn whole_turn(rig: &mut Rig, home: &Home, command: &str) {
    fs::write(home.path("edit-now"), "").unwrap();
    let id = turn(rig, home, command);
    rig.until_state(&id, "ready");
    let request = workspacepb::ReadTurnBaselineRequest {
        session_id: id,
        workspace_id: rig.workspace.clone(),
        root_name: "repo".to_owned(),
        path: "changed".to_owned(),
        ..Default::default()
    };
    let held: workspacepb::ReadTurnBaselineResponse = rig.app.call(&format!("{WORKSPACES}ReadTurnBaseline"), &request).unwrap();
    assert_eq!((held.status.as_str(), held.content.as_str()), ("available", "one"));
}

/// The repositories of the snapshots, by name.
fn shadows(home: &Home) -> Vec<String> {
    let listed: BTreeMap<String, ()> = fs::read_dir(home.data().join("snapshots"))
        .unwrap()
        .map(|entry| (entry.unwrap().file_name().to_string_lossy().into_owned(), ()))
        .collect();
    listed.into_keys().collect()
}

fn restore(home: &Home, args: &[&str]) -> String {
    let mut proc = home.run(home.command(args));
    assert_eq!(proc.exit_code(), 0, "{}", proc.stderr());
    proc.stdout()
}

#[test]
fn a_restore_of_the_database_leaves_the_snapshots_of_the_turns() {
    let home = Home::new();
    let mut rig = Rig::new(&home);
    whole_turn(&mut rig, &home, "first");
    let workspace = rig.workspace.clone();
    rig.host.stop();
    let first = shadows(&home);
    assert!(!first.is_empty());

    // Without the record of its hosts the database is taken for one to copy first.
    fs::remove_file(home.data().join("backups/rust-hosts")).unwrap();
    Rig::again(&home, workspace.clone()).host.stop();
    let listed = restore(&home, &["restore-backup"]);
    let name = listed.split(' ').next().unwrap();
    restore(&home, &["restore-backup", name]);
    assert_eq!(shadows(&home), first);

    let mut rig = Rig::again(&home, workspace);
    whole_turn(&mut rig, &home, "after");
    rig.host.stop();
    assert_eq!(shadows(&home), first);
}

/// The first `diff-tree`, part of the end of a turn, waits until the test releases it.
const HOLDING_GIT: &str = r#"#!/bin/sh
at=${0%/bin/git}
case "$*" in
*diff-tree*)
  if [ -f "$at/hold-once" ]; then
    rm "$at/hold-once"
    : > "$at/holding"
    while [ -d "$at" ] && [ ! -f "$at/release" ]; do sleep 0.05; done
  fi ;;
esac
exec /usr/bin/git "$@"
"#;

#[test]
fn an_app_started_host_nobody_uses_records_the_turns_changes_before_it_stops() {
    let home = Home::new();
    home.script("git", HOLDING_GIT);
    Rig::prepare(&home);
    let mut rig = Rig::over(&home, home.serve_in(home.command(&["serve", "--app-idle-grace"]), &home.data()));
    let id = turn(&mut rig, &home, "late");
    let Rig { mut host, app, workspace } = rig;
    let left = Instant::now();
    drop(app);
    // The turn ends late in the grace, so that its end is still under way when the grace is over.
    // The host caps the end of a turn at eight seconds.
    std::thread::sleep(Duration::from_secs(7));
    fs::write(home.path("hold-once"), "").unwrap();
    fs::write(home.path("edit-now"), "").unwrap();
    until("the end of the turn is held", || home.path("holding").exists());
    std::thread::sleep(PAST_THE_GRACE.saturating_sub(left.elapsed()));
    assert!(host.proc.running(), "the host left in the middle of the end of a turn: {}", host.proc.stderr());
    assert!(home.data().join("host.json").exists(), "the host drains in the middle of the end of a turn");
    fs::write(home.path("release"), "").unwrap();
    assert_eq!(host.proc.exit_code(), 0, "{}", host.proc.stderr());

    let host = home.serve();
    publish_socket(&home, &host);
    let mut app = host.app();
    unlock(&mut app);
    let mut rig = Rig { host, app, workspace };
    let diff = turn_diff(&mut rig, &id);
    assert_eq!(diff.metadata.status, "complete");
    assert!(diff.metadata.files_modified > 0, "{:?}", diff.metadata);
    rig.host.stop();
}
