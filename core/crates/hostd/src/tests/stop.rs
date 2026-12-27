//! The test binary runs itself as the host under test, so a whole process can be signalled and its
//! exit code read.

#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use fugue_proto::generated::fugue::host::v1::{HostStatusRequest, HostStatusResponse};
use fugue_rpc::{current_euid, BoundUnixServer, RpcRouter, ShutdownHandle, UnixServerBuilder};

use super::*;
use crate::hooks::HostHooks;

/// Set in the child: what it does.
const CHILD: &str = "FUGUE_TEST_STOP";
/// A guard against a hang, far under the time the blocked handler sleeps.
const WAIT: Duration = Duration::from_secs(30);
const BLOCK: Duration = Duration::from_secs(120);

fn private_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fgs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn logger(dir: &std::path::Path) -> Arc<HostLogger> {
    Arc::new(HostLogger::open(dir, current_euid().unwrap(), LogLevel::Info).unwrap())
}

/// Written by what a forced exit runs first.
fn killed_marker(logger: &HostLogger) -> PathBuf {
    logger.path().parent().and_then(std::path::Path::parent).unwrap().join("killed")
}

/// The host's runtime, server and stop thread, with one handler that blocks its thread as a plain
/// sleep or a stuck disk does.
fn serve_and_block(mode: &str) -> ! {
    let dir = private_dir(mode);
    let logger = logger(&dir);
    crate::build_runtime().unwrap().block_on(async {
        let (shutdown, seen) = ShutdownHandle::new();
        let state = HostState::for_test(shutdown);
        let marker = killed_marker(&logger);
        state.on_forced_exit(move || std::fs::write(&marker, "").unwrap());
        let limit = if mode.starts_with("deadline") { Duration::from_millis(500) } else { BLOCK };
        watch_stop(Arc::clone(&state), Arc::clone(&logger), limit).unwrap();
        let socket = dir.join("s.sock");
        let bound = BoundUnixServer::bind(UnixServerBuilder::new().socket_path(&socket).build().unwrap()).unwrap();
        let (by_rpc, log, at) = (mode == "deadline-rpc", logger.path(), Arc::clone(&state));
        let routes = RpcRouter::new().route_unary("t.T", "Block", move |_, _: HostStatusRequest| {
            let (state, log) = (Arc::clone(&at), log.clone());
            async move {
                if by_rpc {
                    // What the Shutdown RPC does.
                    state.trigger_shutdown(false, "shutdown");
                }
                println!("\nblocked {}", log.display());
                std::thread::sleep(BLOCK);
                Ok(HostStatusResponse::default())
            }
        });
        std::thread::spawn(move || {
            let mut client = UnixStream::connect(socket).unwrap();
            let head = b"POST /t.T/Block HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: 0\r\n\r\n";
            client.write_all(head).unwrap();
            std::thread::sleep(BLOCK);
        });
        let hooks = Arc::new(HostHooks::new(state, Arc::clone(&logger)));
        let _ = bound.serve(routes, seen, hooks).await;
    });
    std::process::exit(3)
}

fn spawn_child(test: &str, mode: &str, stderr: Stdio) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([test, "--nocapture", "--test-threads=1"])
        .env(CHILD, mode)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .unwrap()
}

/// The exit code, or `None` for a child still running after [`WAIT`], which is then killed.
fn exit_code(mut child: Child) -> Option<i32> {
    let started = std::time::Instant::now();
    while started.elapsed() < WAIT {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    None
}

/// Runs a child to its blocked handler, sends it `signals`, each once the one before is logged,
/// and returns its exit code.
fn stop_a_blocked_host(mode: &str, signals: &[&str]) -> Option<i32> {
    let mut child = spawn_child("a_blocked_handler", mode, Stdio::null());
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let log = loop {
        let line = lines.next().expect_blocked();
        if let Some(path) = line.strip_prefix("blocked ") {
            break PathBuf::from(path);
        }
    };
    for (sent, sig) in signals.iter().enumerate() {
        let started = std::time::Instant::now();
        while sent > 0 && !std::fs::read_to_string(&log).unwrap().contains("stop signal; draining") {
            if started.elapsed() > WAIT {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(Command::new("kill").args([*sig, &child.id().to_string()]).status().unwrap().success());
    }
    let code = exit_code(child);
    let dir = log.parent().and_then(std::path::Path::parent).unwrap();
    assert!(dir.join("killed").exists(), "{mode}: the forced exit left the vendor processes");
    let _ = std::fs::remove_dir_all(dir);
    code
}

trait Blocked {
    fn expect_blocked(self) -> String;
}

impl Blocked for Option<std::io::Result<String>> {
    fn expect_blocked(self) -> String {
        match self {
            Some(Ok(line)) => line,
            other => panic!("the child ended before its handler blocked: {other:?}"),
        }
    }
}

#[test]
fn a_blocked_handler_does_not_hold_off_a_stop() {
    if let Ok(mode) = std::env::var(CHILD) {
        serve_and_block(&mode);
    }
    assert_eq!(stop_a_blocked_host("deadline", &["-TERM"]), Some(1), "one signal, then the deadline");
    assert_eq!(stop_a_blocked_host("deadline-rpc", &[]), Some(1), "the Shutdown RPC, then the deadline");
    assert_eq!(stop_a_blocked_host("twice", &["-TERM", "-TERM"]), Some(0), "a second SIGTERM");
    assert_eq!(stop_a_blocked_host("interrupted", &["-INT", "-INT"]), Some(i32::from(EXIT_INTERRUPTED)), "a second SIGINT");
}

/// A supervisor that stopped reading must not keep the host, and the lock it holds, alive.
#[test]
fn abandoning_with_a_full_stderr_exits() {
    if std::env::var_os(CHILD).is_some() {
        let dir = private_dir("full");
        let state = HostState::for_test(ShutdownHandle::new().0);
        let marker = dir.join("killed");
        state.on_forced_exit(move || std::fs::write(&marker, "").unwrap());
        abandon(&state, &HostLogger::stderr(LogLevel::Info), "serve failed");
    }
    // Both ends share what the child gets, so fill it before the child has it.
    let (_reader, mut writer) = UnixStream::pair().unwrap();
    writer.set_nonblocking(true).unwrap();
    while writer.write(&[0; 4096]).is_ok() {}
    while writer.write(&[0]).is_ok() {}
    writer.set_nonblocking(false).unwrap();
    let child = spawn_child("abandoning_with_a_full_stderr", "abandon", Stdio::from(OwnedFd::from(writer)));
    let id = child.id();
    let code = exit_code(child);
    let dir = std::env::temp_dir().join(format!("fgs-full-{id}"));
    assert!(dir.join("killed").exists(), "abandoning left the vendor processes");
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(code, Some(1));
}
