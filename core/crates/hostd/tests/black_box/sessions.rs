//! Vendor sessions of a real host: what their processes may do and what a stop leaves of them.

use fugue_proto::generated::fugue::vendors::v1 as vendorpb;
use fugue_storage::rusqlite::Connection;
use rustix::process::{Pid, Signal};

use crate::support::{until, Home};
use crate::vendor::{alive, pid_of, published, runs, until_gone, Reap, Rig, VENDORS};

#[test]
fn a_process_of_the_vendor_is_no_client_while_it_starts_or_runs() {
    let home = Home::new();
    std::fs::write(home.path("knock-at-start"), "").unwrap();
    let mut rig = Rig::new(&home);
    let id = rig.start();
    rig.send(&id, "send", "knock now").unwrap();
    for name in ["knocked-at-start", "knocked-in-turn"] {
        let answer = published(&home, name);
        assert!(answer.contains("permission_denied"), "{name}: {answer}");
    }
    rig.host.stop();
}

#[test]
fn a_detached_child_of_the_vendor_ends_with_its_session() {
    let home = Home::new();
    let mut rig = Rig::new(&home);
    let id = rig.start();
    rig.send(&id, "send", "start detached").unwrap();
    let child = pid_of(&home, "detached.pid");
    rig.until_state(&id, "ready");
    assert!(alive(child));
    let request = vendorpb::CloseSessionRequest { command_id: "close".to_owned(), session_id: id.clone(), ..Default::default() };
    let _: vendorpb::CloseSessionResponse = rig.app.call(&format!("{VENDORS}CloseSession"), &request).unwrap();
    until_gone("the detached child", child);
    rig.host.stop();
}

#[test]
fn a_child_nobody_can_place_in_a_session_ends_with_the_host() {
    let home = Home::new();
    let mut rig = Rig::new(&home);
    let id = rig.start();
    rig.send(&id, "send", "start bare").unwrap();
    let child = pid_of(&home, "bare.pid");
    rig.until_state(&id, "ready");
    assert!(alive(child));
    rig.host.stop();
    until_gone("the child that cleared its environment", child);
}

/// The state and the reason of the close of the one session, as the host stored them.
fn stored_close(home: &Home) -> (String, String) {
    let database = Connection::open(home.data().join(fugue_storage::DB_FILE_NAME)).unwrap();
    let row = "SELECT state, close_reason FROM vendor_sessions";
    database.query_row(row, [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
}

/// Stops the host with one signal or two, and holds that none of `processes` is left. With one
/// the host waits for its stop: the vendor is gone when the host is.
fn stop_and_require_gone(rig: &mut Rig, signals: usize, vendor: Pid, processes: &[(&str, Pid)]) {
    rig.host.proc.signal(Signal::TERM);
    if signals > 1 {
        until("the drain begins", || rig.host.proc.stderr().contains("stop signal; draining"));
        rig.host.proc.signal(Signal::TERM);
    }
    assert_eq!(rig.host.proc.exit_code(), 0, "{}", rig.host.proc.stderr());
    if signals == 1 {
        assert!(!runs(vendor), "the vendor outlived the host");
    }
    until_gone("the vendor", vendor);
    for (what, pid) in processes {
        until_gone(what, *pid);
    }
}

/// A stubborn vendor in a turn, with a command and a child that detached itself.
#[test]
fn a_host_that_stops_leaves_no_process_of_its_vendor() {
    for signals in [1, 2] {
        let home = Home::new();
        std::fs::write(home.path("stubborn"), "").unwrap();
        let mut rig = Rig::new(&home);
        let id = rig.start();
        rig.send(&id, "send-1", "start detached").unwrap();
        let detached = pid_of(&home, "detached.pid");
        rig.until_state(&id, "ready");
        rig.send(&id, "send-2", "hold the turn").unwrap();
        let (vendor, child) = (pid_of(&home, "vendor.pid"), pid_of(&home, "child.pid"));
        let stubborn = pid_of(&home, "stubborn.pid");
        let _reap = (Reap(vendor), Reap(child), Reap(stubborn), Reap(detached));
        let left = [("its command", child), ("what it started first", stubborn), ("its detached child", detached)];
        stop_and_require_gone(&mut rig, signals, vendor, &left);
        // A second signal does not wait for the session to be written down as closed.
        if signals == 1 {
            assert_eq!(stored_close(&home), ("closed".to_owned(), "host_stop".to_owned()));
        }
    }
}

#[test]
fn a_stop_ends_a_start_under_way_and_refuses_it() {
    for signals in [1, 2] {
        let home = Home::new();
        std::fs::write(home.path("stubborn"), "").unwrap();
        std::fs::write(home.path("hang-initialize"), "").unwrap();
        let mut rig = Rig::new(&home);
        let mut app = rig.host.app();
        let request = vendorpb::StartSessionRequest {
            command_id: "hanging".to_owned(),
            vendor: vendorpb::Vendor::VENDOR_CLAUDE.into(),
            workspace_id: rig.workspace.clone(),
            ..Default::default()
        };
        let procedure = format!("{VENDORS}StartSession");
        let starting = std::thread::spawn(move || app.call::<_, vendorpb::StartSessionResponse>(&procedure, &request).is_err());
        let (vendor, child) = (pid_of(&home, "vendor.pid"), pid_of(&home, "child.pid"));
        let stubborn = pid_of(&home, "stubborn.pid");
        let _reap = (Reap(vendor), Reap(child), Reap(stubborn));
        stop_and_require_gone(&mut rig, signals, vendor, &[("its command", child), ("what it started first", stubborn)]);
        // Refused, or cut with the connection: the thread ends in a panic of its own then.
        assert!(starting.join().unwrap_or(true), "the start under way was answered as done");
    }
}

#[test]
fn a_session_left_by_a_killed_host_asks_for_a_resume_and_takes_a_send_after_it() {
    let home = Home::new();
    let mut rig = Rig::new(&home);
    let id = rig.start();
    rig.send(&id, "send-1", "hello").unwrap();
    rig.until_state(&id, "ready");
    let vendor = pid_of(&home, "vendor.pid");
    rig.host.proc.signal(Signal::KILL);
    let workspace = rig.workspace.clone();
    drop(rig);
    // The vendor's input ended with the host.
    until_gone("the vendor of the killed host", vendor);

    let mut rig = Rig::again(&home, workspace);
    assert_eq!(rig.session(&id).state, "detached");
    let refused = rig.send(&id, "send-2", "hello again").unwrap_err();
    assert_eq!(refused.code, "failed_precondition", "{refused:?}");
    let request = vendorpb::ResumeSessionRequest {
        command_id: "resume".to_owned(),
        session_id: id.clone(),
        workspace_id: rig.workspace.clone(),
        ..Default::default()
    };
    let _: vendorpb::ResumeSessionResponse = rig.app.call(&format!("{VENDORS}ResumeSession"), &request).unwrap();
    rig.until_state(&id, "ready");
    rig.send(&id, "send-3", "hello again").unwrap();
    rig.until_state(&id, "ready");
    rig.host.stop();
}

/// The host raises its own limit of open files; what it starts for a session gets the one the host
/// was started with.
#[test]
fn a_vendor_keeps_the_open_file_limit_the_host_started_with() {
    let home = Home::new();
    Rig::prepare(&home);
    let mut command = home.command(&[]);
    command = {
        let mut shell = std::process::Command::new("/bin/sh");
        shell.arg("-c").arg("ulimit -S -n 300 && exec \"$0\" serve").arg(command.get_program()).env_clear();
        shell.envs(command.get_envs().filter_map(|(name, value)| Some((name, value?))));
        shell
    };
    let mut rig = Rig::over(&home, home.serve_in(command, &home.data()));
    rig.start();
    assert_eq!(published(&home, "nofile"), "300");
    rig.host.stop();
}
