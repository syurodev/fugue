use std::fs::OpenOptions;
use std::os::unix::fs::{symlink, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

/// A data directory with a logs directory, removed when dropped.
struct Data(PathBuf, u32);

impl Data {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("fugue-log-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let uid = std::fs::metadata(&dir).unwrap().uid();
        let data = Self(dir, uid);
        open_logs(&data.logs(), uid).unwrap();
        data
    }

    fn logs(&self) -> PathBuf {
        self.0.join("logs")
    }

    /// A log as the launcher makes it.
    fn given(&self, number: u64) -> File {
        OpenOptions::new().write(true).create_new(true).mode(0o600).open(self.logs().join(name(number))).unwrap()
    }

    /// A host that writes to a given file, which does not move the stderr of the tests.
    fn host(&self, number: u64, limit: u64) -> Rotating {
        let given = self.given(number);
        let mut host = Rotating::adopt(&self.0, self.1, given.as_fd()).unwrap();
        (host.limit, host.onto_stderr) = (limit, false);
        host
    }

    fn numbers(&self) -> Vec<u64> {
        list(&open_logs(&self.logs(), self.1).unwrap()).unwrap()
    }

    fn read(&self, number: u64) -> String {
        std::fs::read_to_string(self.logs().join(name(number))).unwrap()
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn no_file_passes_the_limit_and_five_are_left_in_the_order_they_were_written() {
    let data = Data::new();
    let mut host = data.host(1, 10);
    for n in 0..9 {
        host.write(format!("line {n}\n").as_bytes());
    }
    assert_eq!(data.numbers(), [5, 6, 7, 8, 9]);
    for (number, n) in (5..=9).zip(4..) {
        assert_eq!(data.read(number), format!("line {n}\n"));
        let meta = std::fs::metadata(data.logs().join(name(number))).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o600);
    }
}

#[test]
fn the_limit_leaves_room_below_the_cap() {
    let data = Data::new();
    let given = data.given(1);
    let host = Rotating::adopt(&data.0, data.1, given.as_fd()).unwrap();
    assert_eq!((host.limit, MAX_FILE, KEEP), ((20 << 20) - (64 << 10), 20 << 20, 5));
}

#[test]
fn what_reached_the_file_without_the_logger_counts() {
    let data = Data::new();
    let mut host = data.host(1, 30);
    // As a panic line: written past the logger, through the same descriptor.
    (&host.file).write_all(b"panicked at somewhere\n").unwrap();
    host.write(b"next line\n");
    assert_eq!((data.numbers(), data.read(2)), (vec![1, 2], "next line\n".to_owned()));
}

#[test]
fn only_a_log_of_the_data_directory_is_taken_over() {
    let data = Data::new();
    let other = data.0.join("host-1.log");
    let outside = File::create(&other).unwrap();
    assert!(Rotating::adopt(&data.0, data.1, outside.as_fd()).is_none(), "a file outside the logs");
    let named = File::create(data.logs().join("trial.log")).unwrap();
    assert!(Rotating::adopt(&data.0, data.1, named.as_fd()).is_none(), "another name");
    let (read, _write) = std::io::pipe().unwrap();
    assert!(Rotating::adopt(&data.0, data.1, read.as_fd()).is_none(), "a pipe");
    let log = data.given(2);
    assert!(Rotating::adopt(&data.0, data.1 + 1, log.as_fd()).is_none(), "another user");
}

#[test]
fn a_linked_or_open_logs_directory_and_a_linked_log_are_refused() {
    let data = Data::new();
    let given = data.given(1);
    std::fs::set_permissions(data.logs(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Rotating::adopt(&data.0, data.1, given.as_fd()).is_none(), "open to others");
    std::fs::set_permissions(data.logs(), std::fs::Permissions::from_mode(0o700)).unwrap();

    let moved = data.0.join("elsewhere");
    std::fs::rename(data.logs(), &moved).unwrap();
    symlink(&moved, data.logs()).unwrap();
    assert!(Rotating::adopt(&data.0, data.1, given.as_fd()).is_none(), "a linked directory");
    std::fs::remove_file(data.logs()).unwrap();
    std::fs::rename(&moved, data.logs()).unwrap();

    // A link where the next file would be: neither followed nor listed.
    let target = data.0.join("target");
    std::fs::write(&target, "kept").unwrap();
    symlink(&target, data.logs().join(name(2))).unwrap();
    let mut host = Rotating::adopt(&data.0, data.1, given.as_fd()).unwrap();
    (host.limit, host.onto_stderr) = (1, false);
    host.write(b"line\n");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept");
    assert_eq!((data.numbers(), data.read(3)), (vec![1, 3], "line\n".to_owned()));
}

#[test]
fn two_hosts_write_in_files_of_their_own_and_keep_each_others() {
    let data = Data::new();
    let mut old = data.host(1, 10);
    old.write(b"old 1\n");
    let mut new = data.host(2, 10);
    for n in 0..8 {
        new.write(format!("new {n}\n").as_bytes());
    }
    // The old one drains: its file is still there, the oldest of the five.
    assert_eq!(data.numbers(), [1, 6, 7, 8, 9]);
    old.write(b"old\n");
    assert_eq!(data.read(1), "old 1\nold\n");
    // And when it starts a file, that is one of its own.
    old.write(b"old 2 is long\n");
    assert_eq!(data.read(9), "new 7\n");
    assert_eq!(data.read(10), "old 2 is long\n");
    assert_eq!(data.numbers(), [6, 7, 8, 9, 10]);
}

#[test]
fn a_file_left_behind_is_let_go_though_a_copy_of_its_descriptor_is_open() {
    let data = Data::new();
    let mut host = data.host(1, 10);
    // As a child between its fork and its exec holds every descriptor of the host.
    let copy = host.file.try_clone().unwrap();
    for n in 0..8 {
        host.write(format!("line {n}\n").as_bytes());
    }
    assert_eq!(data.numbers(), [4, 5, 6, 7, 8]);
    drop(copy);
}

#[test]
fn a_removed_file_or_directory_is_made_again() {
    let data = Data::new();
    let mut host = data.host(1, 1000);
    std::fs::remove_dir_all(data.logs()).unwrap();
    host.write(b"after\n");
    assert_eq!((data.numbers(), data.read(2)), (vec![2], "after\n".to_owned()));
}

#[test]
fn a_full_file_that_cannot_be_followed_takes_no_more() {
    let data = Data::new();
    let mut host = data.host(1, 10);
    host.write(b"first\n");
    std::fs::set_permissions(data.logs(), std::fs::Permissions::from_mode(0o755)).unwrap();
    host.write(b"second\n");
    std::fs::set_permissions(data.logs(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(data.read(1), "first\n");
    host.write(b"third\n");
    assert_eq!(data.read(2), "third\n");
}

/// `/dev/full` answers every write as a full disk does.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_loses_the_lines_and_nothing_else() {
    let data = Data::new();
    let mut host = data.host(1, 1000);
    host.file = OpenOptions::new().write(true).open("/dev/full").unwrap();
    host.write(b"lost\n");
    host.write(b"lost\n");
    assert_eq!(data.numbers(), [1]);
}

const VICTIM_DIR: &str = "FUGUE_LOG_VICTIM_DIR";

/// A host whose stderr is its log, as the launcher starts it. It writes past the logger after the
/// next file was started.
#[test]
#[ignore = "the child process of the redirection test"]
fn redirected_victim() {
    let Some(dir) = std::env::var_os(VICTIM_DIR).map(PathBuf::from) else { return };
    let uid = std::fs::metadata(&dir).unwrap().uid();
    let mut host = Rotating::adopt(&dir, uid, std::io::stderr().as_fd()).unwrap();
    host.limit = 8;
    host.write(b"first\n");
    host.write(b"second\n");
    // Not the print macros: the harness captures those.
    std::io::stderr().write_all(b"on stderr\n").unwrap();
    let mut stdout = std::io::stdout();
    stdout.write_all(b"on stdout\n").unwrap();
    stdout.flush().unwrap();
}

#[test]
#[allow(clippy::disallowed_methods)]
fn stdout_and_stderr_follow_the_next_file() {
    let data = Data::new();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "log_file::tests::redirected_victim", "--ignored", "--nocapture", "--test-threads=1"])
        .env(VICTIM_DIR, &data.0)
        .stdout(std::process::Stdio::null())
        .stderr(data.given(1))
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    assert_eq!(data.read(1), "first\n");
    let next = data.read(2);
    assert!(next.starts_with("second\non stderr\non stdout\n"), "{next:?}");
}
