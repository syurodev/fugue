//! A program that cannot run is a failed start before anything is spawned, so also where a scope
//! tool would start it and answer in its place.

#![allow(clippy::disallowed_methods)]

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

use super::support::*;
use crate::{kind_of, Kind, Options};

/// Written by a child, so that no other test of this process holds it open for writing while it
/// is run.
fn program(path: &Path, content: &str) {
    let write = "printf '%s' \"$1\" >\"$0\" && chmod 700 \"$0\"";
    assert!(Command::new("/bin/sh").args(["-c", write]).arg(path).arg(content).status().unwrap().success());
}

/// The options of a vendor that is `program`, in a scope or without one.
fn options(roots: &Roots, scoped: bool, program: &Path) -> Options {
    let mut options = if scoped { roots.vendor("sess-image", "", "") } else { vendor("") };
    options.argv = vec![OsString::from(program)];
    options
}

#[tokio::test]
async fn a_program_that_cannot_run_is_not_started_with_or_without_a_scope() {
    let cut = format!("#!{}bin/sh-and-more\nexit 0\n", "/".repeat(256 - "#!bin/sh".len()));
    let broken = [("empty", ""), ("text", "exit 0\n"), ("bad-interpreter", "#!/nonexistent/interpreter\n"), ("interpreter-cut-off", &cut)];
    let dir = TempDir::new();
    for (name, content) in broken {
        let path = dir.0.join(name);
        program(&path, content);
        for scoped in [false, true] {
            let roots = Roots::new();
            let Err(error) = host().spawn(options(&roots, scoped, &path)).await else { panic!("{name} scoped={scoped}: started") };
            assert_eq!(kind_of(&error), Some(Kind::StartFailed), "{name} scoped={scoped}: {error}");
            assert!(!roots.proc.join("args").exists(), "{name}: the scope tool was run");
        }
    }
}

/// An interpreter that is named from the working directory is looked for there.
#[tokio::test]
async fn an_interpreter_of_the_working_directory_is_found() {
    let dir = TempDir::new();
    std::os::unix::fs::symlink("/bin/sh", dir.0.join("interpreter")).unwrap();
    let path = dir.0.join("script");
    program(&path, &format!("#!interpreter\n{ECHO}\n"));
    for scoped in [false, true] {
        let roots = Roots::new();
        let mut options = options(&roots, scoped, &path);
        options.cwd = Some(dir.0.clone());
        let (proc, _owned) = ready(&host(), options).await;
        assert_eq!(roots.proc.join("args").exists(), scoped);
        stop(&proc).await;
    }
}
