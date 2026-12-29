//! What a host takes on its command line, what it refuses to start on and what it writes when it
//! serves.

use std::fs;
use std::os::unix::fs::{symlink, DirBuilderExt, MetadataExt, PermissionsExt};
use std::process::Stdio;
use std::time::{Duration, Instant};

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::Sequence;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_storage::Store;

use crate::support::{closed_pipe, Home};

#[test]
fn an_unknown_command_line_exits_two_with_the_usage_and_starts_nothing() {
    let home = Home::new();
    let lines: [&[&str]; 5] =
        [&[], &["--app-idle-grace"], &["serve", "--app-idle-grace=1s"], &["serve", "--app-idle-grace", "more"], &["serve", "--linger"]];
    for args in lines {
        let mut proc = home.run(home.command(args));
        assert_eq!(proc.exit_code(), 2, "{args:?}");
        assert!(proc.stderr().contains("usage:"), "{args:?}: {}", proc.stderr());
        assert!(home.files().is_empty(), "{args:?} wrote {:?}", home.files());
    }
}

#[test]
fn a_serving_host_names_itself_in_a_private_file_and_socket() {
    let home = Home::new();
    let host = home.serve();
    let announced = &host.announced;
    assert_eq!(announced["pid"].as_u64(), Some(u64::from(host.proc.child.id())));
    assert_eq!(announced["socket_path"].as_str(), home.data().join("fugue.sock").to_str());
    assert_eq!(announced["api_versions"], serde_json::json!(["v1"]));
    assert!(!announced["started_at"].as_str().unwrap().is_empty());
    assert!(!announced["host_version"].as_str().unwrap().is_empty());
    assert_eq!(fs::metadata(home.data()).unwrap().mode() & 0o777, 0o700);
    let files = home.files();
    for name in ["host.json", "fugue.sock", "fugue.db", "fugue.lock"] {
        assert_eq!(files.get(name), Some(&0o600), "{name} of {files:?}");
    }
    for (name, mode) in &files {
        assert_eq!(mode & 0o077, 0, "{name} is open to others: {mode:o}");
    }
    host.stop();
}

#[test]
fn a_data_directory_too_deep_for_a_socket_has_it_in_the_runtime_directory() {
    let home = Home::new();
    let deep = home.data().join("d".repeat(100));
    fs::DirBuilder::new().mode(0o700).create(&deep).unwrap();
    let mut command = home.command(&["serve"]);
    command.env("SYNX_FUGUE_DATA_DIR", &deep);
    let host = home.serve_in(command, &deep);
    assert_eq!(host.socket.parent(), Some(home.path("run/fugue").as_path()));
    host.app();
    host.stop();
}

#[test]
fn a_host_told_of_no_data_directory_makes_the_private_default_one() {
    let home = Home::new();
    let data = home.path("home/Fugue");
    let mut command = home.command(&["serve"]);
    command.env_remove("SYNX_FUGUE_DATA_DIR");
    let host = home.serve_in(command, &data);
    assert_eq!(fs::metadata(&data).unwrap().mode() & 0o777, 0o700);
    host.stop();
}

#[test]
fn a_data_directory_that_cannot_be_trusted_or_read_is_refused() {
    let home = Home::new();
    let refused = |data: &std::path::Path, code: i32| {
        let mut command = home.command(&["serve"]);
        command.env("SYNX_FUGUE_DATA_DIR", data);
        let mut proc = home.run(command);
        assert_eq!(proc.exit_code(), code, "{}: {}", data.display(), proc.stderr());
        assert!(!data.join("host.json").exists());
    };
    let dir = |name: &str, mode: u32| {
        let path = home.path(name);
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    };

    let broad = dir("broad", 0o755);
    refused(&broad, 1);
    assert_eq!(fs::metadata(&broad).unwrap().mode() & 0o777, 0o755, "it was changed");

    let link = home.path("link");
    symlink(home.data(), &link).unwrap();
    refused(&link, 1);

    let newer = dir("newer", 0o700);
    let store = Store::open(&newer, &SystemClock, &Sequence::new("host")).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let insert = "INSERT INTO schema_migrations (version, name, applied_at) VALUES (9999, 'newer', '2026-12-29T00:00:00Z')";
        store.call(move |conn| conn.execute(insert, []).map_err(|e| fugue_storage::db_error("seed", e))).await.unwrap();
        store.close(crate::wire::DEADLINE).await.unwrap();
    });
    refused(&newer, 9);

    let held = dir("held", 0o700);
    let _lock = Store::open(&held, &SystemClock, &Sequence::new("host")).unwrap();
    refused(&held, 8);

    // A bad configuration is said to a pipe nobody reads: still the failure code, not a panic.
    let mut command = home.command(&["serve"]);
    command.env("SYNX_FUGUE_DATA_DIR", "not-absolute").stderr(closed_pipe()).stdout(Stdio::null());
    let mut child = command.spawn().unwrap();
    let mut ended = None;
    let start = Instant::now();
    while ended.is_none() && start.elapsed() < crate::wire::DEADLINE {
        std::thread::sleep(Duration::from_millis(10));
        ended = child.try_wait().unwrap();
    }
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(ended.and_then(|status| status.code()), Some(1));
}

#[test]
fn a_second_host_leaves_and_touches_nothing_of_the_first() {
    let home = Home::new();
    let host = home.serve();
    let before = (fs::read(home.data().join("host.json")).unwrap(), home.files());
    let mut second = home.run(home.command(&["serve"]));
    assert_eq!(second.exit_code(), 8, "{}", second.stderr());
    assert!(second.stderr().contains("already locked"), "{}", second.stderr());
    assert_eq!(fs::read(home.data().join("host.json")).unwrap(), before.0);
    assert_eq!(home.files().keys().collect::<Vec<_>>(), before.1.keys().collect::<Vec<_>>());
    let _: hostpb::HostStatusResponse =
        host.cli().call("/fugue.host.v1.HostService/HostStatus", &hostpb::HostStatusRequest::default()).unwrap();
    host.stop();
}
