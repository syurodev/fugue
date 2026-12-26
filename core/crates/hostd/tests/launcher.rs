//! What the launcher of a child refuses to run. `exec` alone would give it to `/bin/sh`, where a
//! direct spawn fails. Alone in its binary: a file that another test of the process still holds
//! open for writing cannot be run.

#![cfg(target_os = "linux")]
// The helpers outside the test are test code too.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use fugue_platform::nofile::{not_started, LAUNCH_ARG};

const HOSTD: &str = env!("CARGO_BIN_EXE_fugue-hostd");

/// `ENOEXEC`, which `std` has no stable kind for.
const NO_PROGRAM: i32 = 8;

fn program(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

fn launched(program: &Path) -> Output {
    Command::new(HOSTD).args([LAUNCH_ARG, "200"]).arg(program).arg("named").output().unwrap()
}

#[test]
fn what_a_direct_spawn_refuses_the_launcher_refuses() {
    let dir = std::env::temp_dir().join(format!("fgh-launch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let ran = dir.join("ran");
    let text = format!("touch '{}'\n", ran.display());
    let image = fs::read(HOSTD).unwrap();
    let mut foreign = image.clone();
    foreign[18..20].copy_from_slice(&[0xff, 0xff]);
    let plain = program(&dir, "text", text.as_bytes());
    let through = format!("#!{}\n", plain.display());
    // The first 256 bytes end after `bin/sh` of a longer name, which the kernel does not run.
    let cut = format!("#!{}bin/sh-and-more\n{text}", "/".repeat(256 - "#!bin/sh".len()));

    let refused = [
        program(&dir, "empty", b""),
        plain,
        program(&dir, "no-interpreter-named", b"#!\nexit 0\n"),
        program(&dir, "interpreter-is-text", through.as_bytes()),
        program(&dir, "not-an-elf", b"\x7fELF and no more of one"),
        program(&dir, "other-machine", &foreign),
        program(&dir, "header-only", &image[..64]),
        program(&dir, "interpreter-cut-off", cut.as_bytes()),
    ];
    for path in &refused {
        assert!(Command::new(path).spawn().is_err(), "a direct spawn runs {}", path.display());
        let output = launched(path);
        let why = not_started(output.status.code(), &output.stderr);
        assert_eq!(why.and_then(|why| why.raw_os_error()), Some(NO_PROGRAM), "{}: {output:?}", path.display());
    }
    assert!(!ran.exists(), "a text file was run as a shell script");

    let absent = program(&dir, "absent-interpreter", b"#!/nonexistent/interpreter\n");
    for path in [absent.as_path(), Path::new("sh")] {
        let output = launched(path);
        let why = not_started(output.status.code(), &output.stderr);
        assert_eq!(why.map(|why| why.kind()), Some(ErrorKind::NotFound), "{}: {output:?}", path.display());
    }

    let script = program(&dir, "script", b"#!/bin/sh\nexit 127\n");
    let nested = format!("#!{}\n", script.display());
    for path in [script, program(&dir, "script-of-a-script", nested.as_bytes())] {
        let output = launched(&path);
        // It ran, and its own 127 is not taken for a start that failed.
        assert_eq!(output.status.code(), Some(127), "{}: {output:?}", path.display());
        assert!(not_started(output.status.code(), &output.stderr).is_none());
    }
    // A short file ends the path of its interpreter, newline or not.
    let output = launched(&program(&dir, "no-newline", b"#!/bin/sh"));
    assert!(output.status.success(), "{output:?}");
    fs::remove_dir_all(&dir).unwrap();
}
