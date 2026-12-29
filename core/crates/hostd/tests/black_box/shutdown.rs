//! How a serving host is told to end, and what it leaves.

use std::time::{Duration, Instant};

use fugue_proto::generated::fugue::host::v1 as hostpb;
use rustix::process::Signal;

use crate::support::{until, Home};
use crate::wire::{Next, Refusal};

const HOST: &str = "/fugue.host.v1.HostService/";
/// The data directory of a host that ended, with the permission bits.
const LEFT: [(&str, u32); 5] =
    [("backups", 0o700), ("backups/rust-hosts", 0o600), ("fugue.db", 0o600), ("fugue.lock", 0o600), ("logs", 0o700)];

/// The write-ahead log of the database, which a clean stop folds into it.
const LOG: [&str; 2] = ["fugue.db-wal", "fugue.db-shm"];

/// `log_folded`: a stop that was not cut leaves no write-ahead log beside the database.
fn assert_left(home: &Home, log_folded: bool) {
    let files = home.files();
    for (name, mode) in LEFT {
        assert_eq!(files.get(name), Some(&mode), "{name} of {files:?}");
    }
    for gone in ["host.json", "fugue.sock"] {
        assert!(!files.contains_key(gone), "{gone} is left: {files:?}");
    }
    for gone in LOG.iter().filter(|_| log_folded) {
        assert!(!files.contains_key(*gone), "{gone} is left: {files:?}");
    }
}

fn shutdown(command_id: &str, force: bool) -> hostpb::ShutdownRequest {
    hostpb::ShutdownRequest { command_id: command_id.to_owned(), force, ..Default::default() }
}

#[test]
fn a_shutdown_drains_ends_every_stream_and_leaves_no_discovery_file() {
    let home = Home::new();
    home.config("[host]\nheavy_commands = 1\n");
    let mut host = home.serve();
    let (mut control, holder, waiter, watcher) = (host.cli(), host.cli(), host.cli(), host.cli());
    let acquire = format!("{HOST}AcquireHeavySlot");
    let request = hostpb::AcquireHeavySlotRequest::default();
    let mut held = holder.stream(&acquire, &request);
    assert!(held.message::<hostpb::AcquireHeavySlotResponse>().acquired);
    let mut queued = waiter.stream(&acquire, &request);
    assert!(!queued.has_answered(), "a second slot was granted");
    let mut events =
        watcher.stream(&format!("{HOST}Subscribe"), &hostpb::SubscribeRequest { topic: "host".to_owned(), ..Default::default() });
    let first: hostpb::SubscribeResponse = events.message();
    assert!(matches!(first.kind, Some(hostpb::subscribe_response::Kind::Snapshot(_))));

    let blank: Result<hostpb::ShutdownResponse, Refusal> = control.call(&format!("{HOST}Shutdown"), &shutdown("   ", false));
    assert_eq!(blank.unwrap_err().code, "invalid_argument");
    let _: hostpb::ShutdownResponse = control.call(&format!("{HOST}Shutdown"), &shutdown("black-box", false)).unwrap();

    assert!(matches!(held.next::<hostpb::AcquireHeavySlotResponse>(), Next::End(None)));
    assert!(matches!(queued.next::<hostpb::AcquireHeavySlotResponse>(), Next::End(Some(refusal)) if refusal.code == "unavailable"));
    let mut kinds = Vec::new();
    loop {
        match events.next::<hostpb::SubscribeResponse>() {
            Next::Message(message) => match message.kind {
                Some(hostpb::subscribe_response::Kind::Event(event)) => kinds.push(event.r#type),
                Some(hostpb::subscribe_response::Kind::End(_)) => kinds.push("end".to_owned()),
                _ => panic!("an answer of no kind"),
            },
            Next::End(refusal) => {
                assert_eq!(refusal, None);
                break;
            }
        }
    }
    assert!(kinds.contains(&"host.draining".to_owned()), "{kinds:?}");
    assert_eq!(kinds.last().map(String::as_str), Some("end"));
    assert_eq!(host.proc.exit_code(), 0, "{}", host.proc.stderr());
    assert_left(&home, true);
}

#[test]
fn a_forced_shutdown_cuts_what_is_running_and_exits_cleanly() {
    let home = Home::new();
    let mut host = home.serve();
    let mut held = host.cli();
    held.hold_hello();
    let mut control = host.cli();
    let asked = Instant::now();
    // A forced drain may close the connection before its own answer.
    let status = control.post(&format!("{HOST}Shutdown"), "application/proto", &fugue_rpc::encode_message(&shutdown("force", true))).0;
    assert_eq!(status, 200);
    assert_eq!(host.proc.exit_code(), 0, "{}", host.proc.stderr());
    // A drain that is not forced cuts the held request only after five seconds.
    assert!(asked.elapsed() < Duration::from_secs(4), "the forced drain took {:?}", asked.elapsed());
    assert_left(&home, true);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Nothing,
    /// A request under way, answered after the host is announced no longer.
    Answered,
    /// A request under way that never ends: a second signal ends the drain.
    CutByTheSecond,
}

/// One stop signal drains and exits with the code of the signal; the host is announced no longer
/// while it still answers; a second signal ends a drain that a request holds open.
#[test]
fn stop_signals_drain_the_host_and_a_second_one_ends_the_wait() {
    let cases = [
        (Signal::TERM, 0, Held::Nothing),
        (Signal::INT, 130, Held::Nothing),
        (Signal::TERM, 0, Held::Answered),
        (Signal::TERM, 0, Held::CutByTheSecond),
        (Signal::INT, 130, Held::CutByTheSecond),
    ];
    for (signal, code, held) in cases {
        let home = Home::new();
        let mut host = home.serve();
        let mut request = host.connect();
        let body = (held != Held::Nothing).then(|| request.hold_hello());
        host.proc.signal(signal);
        if let Some(body) = body {
            // The drain has begun: nothing new finds the host, which the request keeps running.
            until("the socket and host.json go", || !host.socket.exists() && !home.data().join("host.json").exists());
            assert!(host.proc.running(), "the drain did not wait for the request");
            if held == Held::Answered {
                // Well inside the five seconds a drain gives a request: one that cuts at once is
                // seen to have done it.
                std::thread::sleep(Duration::from_secs(2));
                // Answered, though with the refusal of a host that drains.
                assert_eq!(request.finish(&body), 503);
                drop(request);
            } else {
                host.proc.signal(signal);
            }
        }
        assert_eq!(host.proc.exit_code(), code, "{signal:?}, {held:?}: {}", host.proc.stderr());
        let second = host.proc.stderr().contains("second stop signal; ending the drain wait");
        assert_eq!(second, held == Held::CutByTheSecond, "{}", host.proc.stderr());
        assert_left(&home, held != Held::CutByTheSecond);
    }
}
