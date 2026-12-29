//! Vendor sessions of a real host: what their processes may do and what a stop leaves of them.

use fugue_proto::generated::fugue::vendors::v1 as vendorpb;
use rustix::process::Signal;

use crate::support::Home;
use crate::vendor::{alive, pid_of, published, until_gone, Rig, VENDORS};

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
#[cfg(target_os = "linux")]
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

#[test]
fn a_stop_ends_a_start_under_way_and_refuses_it() {
    let home = Home::new();
    let mut rig = Rig::new(&home);
    std::fs::write(home.path("hang-initialize"), "").unwrap();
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
    rig.host.proc.signal(Signal::TERM);
    // Refused, or cut with the connection: the thread ends in a panic of its own then.
    assert!(starting.join().unwrap_or(true), "the start under way was answered as done");
    assert_eq!(rig.host.proc.exit_code(), 0, "{}", rig.host.proc.stderr());
    until_gone("the vendor of the start", vendor);
    until_gone("its child", child);
}

/// One signal ends the drain cleanly; a second one, with a request holding the drain open, cuts it.
/// Neither leaves the vendor, its command or a child that detached itself.
#[test]
fn a_host_that_stops_leaves_no_process_of_its_vendor() {
    for twice in [false, true] {
        let home = Home::new();
        let mut rig = Rig::new(&home);
        let id = rig.start();
        rig.send(&id, "send-1", "start detached").unwrap();
        let detached = pid_of(&home, "detached.pid");
        rig.until_state(&id, "ready");
        rig.send(&id, "send-2", "hold the turn").unwrap();
        let (vendor, child) = (pid_of(&home, "vendor.pid"), pid_of(&home, "child.pid"));
        let mut held = rig.host.connect();
        if twice {
            held.hold_hello();
        }
        rig.host.proc.signal(Signal::TERM);
        if twice {
            let socket = rig.host.socket.clone();
            crate::support::until("the drain begins", || !socket.exists());
            rig.host.proc.signal(Signal::TERM);
        }
        assert_eq!(rig.host.proc.exit_code(), 0, "{}", rig.host.proc.stderr());
        for (what, pid) in [("the vendor", vendor), ("its command", child), ("its detached child", detached)] {
            until_gone(what, pid);
        }
        let mut again = Rig::again(&home, rig.workspace.clone());
        // A second signal does not wait for the session to be written down as closed.
        if !twice {
            assert_eq!(again.session(&id).state, "closed");
        }
        again.host.stop();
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
