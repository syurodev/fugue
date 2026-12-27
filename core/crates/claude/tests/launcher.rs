//! A CLI that has the executable bit and cannot run, through the launcher that the host starts it
//! with: every way it is asked says that it never started. The launcher is this program, as it is
//! the host's own there, so there is no test harness.

#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used)]

use std::borrow::Cow;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::Arc;

use fugue_claude::{ClaudeAdapter, ClaudeConfig};
use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::Error;
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::nofile;
use fugue_process::{kind_of, Kind, ProcessHost};
use fugue_transcript::Redactor;
use fugue_vendor_contract::{AccountHome, Adapter, StartSpec};
use tokio_util::sync::CancellationToken;

const LIMITED: &str = "limited";

struct Plain;

impl Redactor for Plain {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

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
    let temp = std::env::temp_dir().join(format!("fugue-claude-launch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp);
    fs::create_dir_all(&temp).unwrap();
    let temp = fs::canonicalize(temp).unwrap();
    // Written before the runtime and its children: a file open for writing cannot be run.
    let program = |name: &str, content: &[u8]| {
        fs::write(temp.join(name), content).unwrap();
        fs::set_permissions(temp.join(name), fs::Permissions::from_mode(0o700)).unwrap();
    };
    program("bad-interpreter", b"#!/nonexistent/interpreter\n");
    // A direct spawn of macOS would run these two in the shell.
    program("empty", b"");
    program("text", b"exit 0\n");
    // The name, and whether the file is refused before anything is spawned.
    let mut broken = vec![("bad-interpreter", true), ("empty", true), ("text", true)];
    if cfg!(target_os = "macos") {
        // The header of a program of a processor no Mac of today runs: only `exec` finds that out,
        // so it is the launcher that says so.
        let header = [0xfeed_face_u32, 12, 0, 2, 0, 0, 0].map(u32::to_le_bytes).concat();
        program("other-processor", &header);
        broken.push(("other-processor", false));
    }
    if cfg!(target_os = "linux") {
        program("bad-elf", b"\x7fELF and no more of one");
        // Scripts of scripts, past what is followed: only `exec` finds that they are too many, so
        // it is the launcher that says so.
        for step in 0..8 {
            program(&format!("too-deep-{step}"), format!("#!{}/too-deep-{}\n", temp.display(), step + 1).as_bytes());
        }
        program("too-deep-8", b"#!/bin/sh\n");
        broken.extend([("bad-elf", true), ("too-deep-0", false)]);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    for (name, refused) in broken {
        runtime.block_on(never_starts(&temp, name, refused));
    }
    fs::remove_dir_all(&temp).unwrap();
    ExitCode::SUCCESS
}

fn failed_to_start<T>(result: Result<T, Error>, what: &str) {
    let Err(error) = result else { panic!("{what}: a CLI that cannot run answered") };
    assert_eq!(kind_of(&error), Some(Kind::StartFailed), "{what}: {error}");
}

async fn never_starts(temp: &Path, name: &str, refused: bool) {
    let processes = ProcessHost::new(std::env::var_os("PATH").unwrap(), |_| {});
    let ids = Arc::new(UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom)));
    let mut config = ClaudeConfig::new(processes, Arc::new(Plain), ids);
    config.binary = temp.join(name);
    config.listing_dir = temp.join("listing");
    let adapter = ClaudeAdapter::new(config);
    let (home, cancel) = (AccountHome::default(), CancellationToken::new());

    failed_to_start(adapter.probe(&home, &cancel).await, name);
    failed_to_start(adapter.list_models(&home).await, name);
    let spec = StartSpec { session_id: format!("launch-{name}"), cwd: temp.to_path_buf(), ..StartSpec::default() };
    failed_to_start(adapter.open(&spec).await, name);

    let login = adapter.login(&home, &cancel).await;
    if refused {
        return failed_to_start(login, name);
    }
    // A login is under way before its CLI is known to run: the reason is among the lines it relays.
    let mut run = login.unwrap();
    let mut said = String::new();
    while let Some(line) = run.next_line().await {
        said.push_str(line.reveal());
    }
    assert!(said.contains("could not be started"), "{name}: {said}");
    assert_eq!(run.wait().await, Some(i32::from(nofile::EXIT_NOT_STARTED)), "{name}");
}
