use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;

use super::*;

fn program(path: &Path, mode: u32) {
    fs::write(path, "#!/bin/sh\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fugue-hostd-bridge-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bin")).unwrap();
    // As `beside` resolves it: the temporary directory of macOS is behind a link.
    dir.canonicalize().unwrap()
}

#[test]
fn the_bridge_is_the_program_beside_the_host_itself() {
    let dir = scratch("beside");
    let (host, bridge) = (dir.join("bin/fugue-hostd"), dir.join("bin/fugue-mcp-bridge"));
    program(&host, 0o700);
    program(&bridge, 0o700);
    // A link to the host elsewhere, with a program of the bridge's name next to the link.
    let link = dir.join("fugue-hostd");
    symlink(&host, &link).unwrap();
    program(&dir.join("fugue-mcp-bridge"), 0o700);
    let socket = dir.join("host.sock");
    let found = Bridge { binary: bridge.to_str().unwrap().to_owned(), socket: socket.to_str().unwrap().to_owned() };
    assert_eq!(Bridge::beside(&host, &socket), Some(found.clone()));
    assert_eq!(Bridge::beside(&link, &socket), Some(found));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn there_is_no_bridge_without_a_program_to_run_or_an_absolute_socket() {
    let dir = scratch("missing");
    let (host, bridge) = (dir.join("bin/fugue-hostd"), dir.join("bin/fugue-mcp-bridge"));
    program(&host, 0o700);
    let socket = dir.join("host.sock");
    assert_eq!(Bridge::beside(&host, &socket), None, "nothing is there");
    fs::create_dir(&bridge).unwrap();
    assert_eq!(Bridge::beside(&host, &socket), None, "a directory is no program");
    fs::remove_dir(&bridge).unwrap();
    program(&bridge, 0o600);
    assert_eq!(Bridge::beside(&host, &socket), None, "it cannot be run");
    program(&bridge, 0o700);
    assert!(Bridge::beside(&host, &socket).is_some());
    assert_eq!(Bridge::beside(&host, Path::new("host.sock")), None, "a relative socket");
    fs::remove_dir_all(&dir).unwrap();
}
