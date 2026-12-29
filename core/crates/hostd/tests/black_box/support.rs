//! A scratch home for one host, the process of the binary and what it left on disk. Nothing of
//! this machine's Fugue, `claude` or `gh` is read: the environment is exactly what is given here.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fugue_proto::generated::fugue::host::v1 as hostpb;
use rustix::process::{kill_process, Pid, Signal};

use crate::wire::{Conn, DEADLINE};

pub(crate) const HOSTD: &str = env!("CARGO_BIN_EXE_fugue-hostd");

/// Waits for a state; what is waited for is brought about by what was just done.
pub(crate) fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < DEADLINE, "{what} did not happen");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The directories of one test, removed with it.
pub(crate) struct Home {
    root: PathBuf,
}

impl Home {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Short: a socket's path has a limit, and the macOS temporary directory is long.
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = Path::new("/tmp").join(format!("fgb-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for name in ["", "data", "home", "bin", "run", "fugue", "logs"] {
            fs::DirBuilder::new().mode(0o700).create(root.join(name)).unwrap();
        }
        // As the macOS temporary directory is a link, and a data directory reached through one is
        // refused.
        let root = fs::canonicalize(root).unwrap();
        let home = Self { root };
        // In front of what the machine has: a test that means to run one puts its own.
        for name in ["claude", "codex", "gh"] {
            home.script(name, "#!/bin/sh\nexit 1\n");
        }
        home
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    pub(crate) fn data(&self) -> PathBuf {
        self.path("data")
    }

    pub(crate) fn config(&self, toml: &str) {
        fs::write(self.path("fugue/config.toml"), toml).unwrap();
    }

    /// Puts a script on the host's `PATH` as `name`.
    pub(crate) fn script(&self, name: &str, text: &str) {
        let path = self.path("bin").join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    pub(crate) fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(HOSTD);
        command.args(args).env_clear().stdin(Stdio::null()).current_dir(self.path("home"));
        command.env("PATH", format!("{}:/usr/bin:/bin", self.path("bin").display()));
        for (name, at) in [
            ("SYNX_FUGUE_DATA_DIR", "data"),
            ("SYNX_FUGUE_HOME", "fugue"),
            ("HOME", "home"),
            ("XDG_RUNTIME_DIR", "run"),
            ("XDG_CONFIG_HOME", "home"),
        ] {
            command.env(name, self.path(at));
        }
        command
    }

    /// Starts `command`, its output in files of this home.
    pub(crate) fn run(&self, mut command: Command) -> Proc {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let (out, err) = (self.path(&format!("logs/{n}.out")), self.path(&format!("logs/{n}.err")));
        command.stdout(Stdio::from(File::create(&out).unwrap())).stderr(Stdio::from(File::create(&err).unwrap()));
        let child = command.spawn().unwrap();
        Proc { watch: watchdog(child.id()), child, out, err }
    }

    /// A host that serves: its `host.json` names it.
    pub(crate) fn serve_in(&self, command: Command, data: &Path) -> Host {
        let mut proc = self.run(command);
        let pid = u64::from(proc.child.id());
        let mut announced = serde_json::Value::Null;
        until("the host announces itself", || {
            assert!(proc.child.try_wait().unwrap().is_none(), "the host ended: {}", proc.stderr());
            announced = fs::read(data.join("host.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            announced["pid"].as_u64() == Some(pid)
        });
        let socket = PathBuf::from(announced["socket_path"].as_str().unwrap());
        Host { proc, socket, announced }
    }

    pub(crate) fn serve(&self) -> Host {
        self.serve_in(self.command(&["serve"]), &self.data())
    }

    /// The data directory: every entry and its permission bits.
    pub(crate) fn files(&self) -> BTreeMap<String, u32> {
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, u32>) {
            for entry in fs::read_dir(dir).unwrap().map(Result::unwrap) {
                let meta = fs::symlink_metadata(entry.path()).unwrap();
                let name = entry.path().strip_prefix(base).unwrap().to_string_lossy().into_owned();
                // It comes and goes with a write that is under way.
                if name != "fugue.db-journal" {
                    out.insert(name, meta.mode() & 0o777);
                }
                if meta.is_dir() {
                    walk(&entry.path(), base, out);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.data(), &self.data(), &mut out);
        out
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A process this test started; it does not outlive the test.
pub(crate) struct Proc {
    pub(crate) child: Child,
    watch: Child,
    out: PathBuf,
    err: PathBuf,
}

impl Proc {
    pub(crate) fn stdout(&self) -> String {
        fs::read_to_string(&self.out).unwrap_or_default()
    }

    pub(crate) fn stderr(&self) -> String {
        fs::read_to_string(&self.err).unwrap_or_default()
    }

    pub(crate) fn pid(&self) -> Pid {
        Pid::from_raw(i32::try_from(self.child.id()).unwrap()).unwrap()
    }

    pub(crate) fn signal(&self, signal: Signal) {
        kill_process(self.pid(), signal).unwrap();
    }

    pub(crate) fn running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// The exit code of the process, which what was just done ends.
    pub(crate) fn exit_code(&mut self) -> i32 {
        let mut code = None;
        until("the process ends", || {
            code = self.child.try_wait().unwrap().map(|status| status.code());
            code.is_some()
        });
        code.flatten().unwrap_or_else(|| panic!("a signal ended the process: {}", self.stderr()))
    }
}

/// Ends the process `pid` when this test process is gone without having done so: the pipe the
/// shell reads closes with it. The shell has a group of its own, which what kills the tests' group
/// does not reach, and ends the host as a stop signal does, so that the host ends its vendor. It
/// waits twice the host's `KILL_AFTER` (five seconds) before it kills the host, so that the host
/// has killed a vendor that stays by then.
fn watchdog(pid: u32) -> Child {
    let script = r#"read gone || { kill -TERM "$0" 2>/dev/null; sleep 10; kill -KILL "$0" 2>/dev/null; }"#;
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", script, &pid.to_string()]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    shell.process_group(0).spawn().unwrap()
}

impl Drop for Proc {
    fn drop(&mut self) {
        // First the watchdog: once the process is reaped its pid may be another's.
        let _ = self.watch.kill();
        let _ = self.watch.wait();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A serving host.
pub(crate) struct Host {
    pub(crate) proc: Proc,
    pub(crate) socket: PathBuf,
    /// Its `host.json`.
    pub(crate) announced: serde_json::Value,
}

impl Host {
    pub(crate) fn connect(&self) -> Conn {
        Conn::open(&self.socket)
    }

    pub(crate) fn client(&self, kind: hostpb::ClientKind) -> Conn {
        let mut conn = self.connect();
        conn.hello(kind).unwrap();
        conn
    }

    pub(crate) fn cli(&self) -> Conn {
        self.client(hostpb::ClientKind::CLIENT_KIND_CLI)
    }

    pub(crate) fn app(&self) -> Conn {
        self.client(hostpb::ClientKind::CLIENT_KIND_APP)
    }

    /// Ends the host as a stop signal does, which must be a clean end.
    pub(crate) fn stop(mut self) {
        self.proc.signal(Signal::TERM);
        assert_eq!(self.proc.exit_code(), 0, "{}", self.proc.stderr());
    }
}

/// Everything a process writes on stderr is read by nobody: the pipe is closed before it starts.
pub(crate) fn closed_pipe() -> Stdio {
    let (read, write) = std::io::pipe().unwrap();
    drop(read);
    Stdio::from(write)
}
