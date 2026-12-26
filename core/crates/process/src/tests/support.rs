use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[cfg(not(target_os = "macos"))]
use crate::procfs::Procfs;
use crate::signal::{signal_verified, Sig};
use crate::spawn::Limits;
use crate::table::{Table, TokenError};
use crate::{Env, Event, LineReader, Options, OutputPipe, Paths, Process, ProcessHost, StopOutcome};

pub(crate) const SLEEP: &str = "echo READY; exec sleep 1000";
pub(crate) const IGNORE_ALL: &str = "trap '' INT TERM; echo READY; while :; do sleep 1; done";
pub(crate) const ECHO: &str = "echo READY; exec cat";

pub(crate) fn search_path() -> OsString {
    std::env::var_os("PATH").unwrap_or_default()
}

pub(crate) type Events = Arc<Mutex<Vec<Event>>>;

/// A host whose sweeps run by themselves (`periodic`) or only when a test calls `tick`.
pub(crate) fn host_with(periodic: bool) -> (ProcessHost, Events) {
    let events: Events = Events::default();
    let seen = Arc::clone(&events);
    let report = Arc::new(move |event| seen.lock().unwrap().push(event));
    let mut host = ProcessHost::build(search_path(), report, periodic);
    // Reached only by a hang: the fake launcher is a shell script, which a busy machine may not
    // run within the host's own limit.
    set_limits(&mut host, Limits { probe: HANG, token: HANG, scope: HANG });
    (host, events)
}

const HANG: Duration = Duration::from_secs(60);

/// For a test in which a limit is meant to run out. Only on a host nothing else holds yet.
pub(crate) fn set_limits(host: &mut ProcessHost, limits: Limits) {
    Arc::get_mut(&mut host.0).unwrap().limits = limits;
}

/// A host whose scope limit is short, for a test of a scope that is never verified.
pub(crate) fn host_without_scope() -> ProcessHost {
    let mut host = host();
    set_limits(&mut host, Limits { probe: HANG, token: HANG, scope: Duration::from_millis(200) });
    host
}

pub(crate) fn host() -> ProcessHost {
    host_with(true).0
}

pub(crate) fn env(extra: &[(&str, &str)]) -> Env {
    let mut env: Env = [("PATH", search_path())].into_iter().collect();
    for (name, value) in extra {
        env.set(*name, *value);
    }
    env
}

/// A fake vendor run by the shell, without a scope.
pub(crate) fn vendor(script: &str) -> Options {
    let argv = ["/bin/sh", "-c", script].map(OsString::from).to_vec();
    Options { argv, env: env(&[]), ..Options::default() }
}

pub(crate) struct TempDir(pub PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("fugue-process-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

pub(crate) fn manager_rel() -> String {
    let uid = rustix::process::getuid().as_raw();
    format!("user.slice/user-{uid}.slice/user@{uid}.service")
}

pub(crate) const BOOT: &str = "boot-uuid-1234";

/// Fake `/sys/fs/cgroup` and `/proc`.
pub(crate) struct Roots {
    pub _dir: TempDir,
    pub cgroup: PathBuf,
    pub proc: PathBuf,
}

impl Roots {
    pub(crate) fn new() -> Self {
        let dir = TempDir::new();
        let (cgroup, proc) = (dir.0.join("cgroup"), dir.0.join("proc"));
        write(&cgroup.join("cgroup.controllers"), "cpu memory pids\n");
        fs::create_dir_all(cgroup.join(manager_rel())).unwrap();
        write(&proc.join("sys/kernel/random/boot_id"), &format!("{BOOT}\n"));
        write(&proc.join("self/cgroup"), &format!("0::/{}/init.scope\n", manager_rel()));
        Self { _dir: dir, cgroup, proc }
    }

    pub(crate) fn paths(&self) -> Paths {
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/fake-systemd-run.sh");
        Paths { cgroup_root: Some(self.cgroup.clone()), proc_root: Some(self.proc.clone()), systemd_run: Some(fake) }
    }

    /// A fake vendor that the fake launcher puts in a fake scope.
    pub(crate) fn vendor(&self, session: &str, script: &str, override_cgroup: &str) -> Options {
        let mut options = vendor(script);
        options.env = env(&[
            ("FAKE_CGROUP_ROOT", self.cgroup.to_str().unwrap()),
            ("FAKE_PROC_ROOT", self.proc.to_str().unwrap()),
            ("FAKE_PROC_CGROUP_OVERRIDE", override_cgroup),
        ]);
        options.session_id = session.to_owned();
        options.xdg_runtime_dir = "/run/user/1000".to_owned();
        options.paths = self.paths();
        options
    }

    pub(crate) fn scope_dir(&self, unit: &str) -> PathBuf {
        self.cgroup.join(manager_rel()).join("app.slice").join(unit)
    }

    pub(crate) fn stat(&self, pid: i32, state: &str, start: u64) {
        let line = format!("{pid} (vendor) {state} 1 {pid} {pid} 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0\n");
        write(&self.proc.join(format!("{pid}/stat")), &line);
    }

    /// Makes the fake kernel place `pid` at `rel` of the user manager's `app.slice`.
    pub(crate) fn place(&self, pid: i32, rel: &str) {
        write(&self.proc.join(format!("{pid}/cgroup")), &format!("0::/{}/app.slice/{rel}\n", manager_rel()));
    }
}

pub(crate) fn mark_empty(scope: &Path) {
    write(&scope.join("cgroup.events"), "populated 0\nfrozen 0\n");
    write(&scope.join("cgroup.procs"), "");
}

/// A process of this test, killed when the test ends however it ends. The start token is read
/// at once, so a reused pid is never signalled.
pub(crate) struct Owned {
    pub pid: i32,
    token: Option<String>,
}

pub(crate) fn real_token(pid: i32) -> Result<String, TokenError> {
    #[cfg(target_os = "macos")]
    return crate::macos::Sysctl.start_token(pid);
    #[cfg(not(target_os = "macos"))]
    Procfs::new("/proc").start_token(pid)
}

impl Owned {
    pub(crate) fn new(pid: i32) -> Self {
        Self { pid, token: real_token(pid).ok() }
    }

    pub(crate) fn kill(&self) {
        if let Some(token) = &self.token {
            signal_verified(self.pid, Sig::KILL, || real_token(self.pid).as_ref() == Ok(token)).unwrap();
        }
    }

    pub(crate) fn alive(&self) -> bool {
        self.token.as_ref().is_some_and(|token| real_token(self.pid).as_ref() == Ok(token))
    }

    /// Waits until the process is gone or a zombie.
    pub(crate) async fn gone(&self) {
        until(|| match real_token(self.pid) {
            Ok(now) => Some(&now) != self.token.as_ref(),
            Err(err) => err == TokenError::NotLive,
        })
        .await;
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Waits for a condition only the kernel can bring about, by yielding to it. Works with a
/// paused clock; panics rather than hang.
pub(crate) async fn until(mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "condition not reached");
        tokio::task::yield_now().await;
        std::thread::yield_now();
    }
}

/// Until its `setsid`, a child started in the background is in its leader's group, where whatever
/// reaches the group reaches it too.
#[cfg(target_os = "linux")]
pub(crate) async fn own_group(pid: i32) {
    let pid = rustix::process::Pid::from_raw(pid);
    until(|| rustix::process::getpgid(pid).ok() == pid).await;
}

pub(crate) async fn line(reader: &mut LineReader<OutputPipe>) -> String {
    String::from_utf8(reader.read_line().await.unwrap()).unwrap()
}

pub(crate) async fn pid_line(reader: &mut LineReader<OutputPipe>, prefix: &str) -> i32 {
    let text = line(reader).await;
    text.strip_prefix(prefix).unwrap_or_else(|| panic!("want {prefix}, got {text}")).parse().unwrap()
}

/// Reads stdout to its end in the background, as an adapter does.
pub(crate) fn drain(mut reader: LineReader<OutputPipe>) {
    tokio::spawn(async move { while reader.read_line().await.is_ok() {} });
}

/// A spawned vendor that printed `READY`, with its remaining stdout drained.
pub(crate) async fn ready(host: &ProcessHost, options: Options) -> (Arc<Process>, Owned) {
    let proc = host.spawn(options).await.unwrap();
    let owned = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    assert_eq!(line(&mut stdout).await, "READY");
    drain(stdout);
    (Arc::new(proc), owned)
}

pub(crate) async fn stop(proc: &Process) -> StopOutcome {
    proc.stop(&CancellationToken::new()).await
}

/// Keeps a paused clock from advancing by itself until dropped.
pub(crate) fn hold_clock() -> std::sync::mpsc::Sender<()> {
    let (release, released) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || released.recv());
    release
}

pub(crate) type Steps = mpsc::UnboundedReceiver<&'static str>;

pub(crate) fn record_steps(options: &mut Options) -> Steps {
    let (tell, told) = mpsc::unbounded_channel();
    options.on_escalation = Some(Arc::new(move |step| {
        let _ = tell.send(step);
    }));
    told
}

/// Advances the paused clock until the next escalation step, for a vendor that the current step
/// cannot end.
pub(crate) async fn advance_to_next(steps: &mut Steps) -> &'static str {
    loop {
        if let Ok(step) = steps.try_recv() {
            return step;
        }
        tokio::time::advance(Duration::from_millis(100)).await;
    }
}

/// Advances the paused clock in small steps until the task ends, once what it waits for in the
/// real world has happened.
pub(crate) async fn drive<T>(task: tokio::task::JoinHandle<T>) -> T {
    while !task.is_finished() {
        tokio::time::advance(Duration::from_millis(10)).await;
    }
    #[allow(clippy::disallowed_types)]
    task.await.unwrap()
}

/// Whether `pid` is still a process, a zombie included.
pub(crate) fn unreaped(pid: i32) -> bool {
    rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid).unwrap()) != Err(rustix::io::Errno::SRCH)
}
