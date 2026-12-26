//! The host's log: one line a message on stderr, where the Go host writes its own. Whoever starts
//! the host decides where that goes; the desktop gives it `<data_dir>/logs/host-<n>.log`.

use std::io::{self, Write};
use std::os::fd::AsFd;
#[cfg(test)]
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use fugue_platform::clock::rfc3339_utc;
use rustix::event::{poll, PollFd, PollFlags, Timespec};

use crate::config::LogLevel;

/// The longest line, newline included: what a pipe takes in one write without splitting it.
const LINE_MAX: usize = 4096;

enum Sink {
    Stderr,
    /// Tests read what was logged from a file of their own.
    #[cfg(test)]
    File(PathBuf, std::fs::File),
}

/// Structured logger writing fixed-format non-secret lines.
pub struct HostLogger {
    min_level: LogLevel,
    sink: Mutex<Sink>,
}

impl HostLogger {
    pub fn stderr(min_level: LogLevel) -> Self {
        Self { min_level, sink: Mutex::new(Sink::Stderr) }
    }

    /// A logger into a new file under `<dir>/logs`.
    #[cfg(test)]
    pub fn open(dir: &Path, _uid: u32, min_level: LogLevel) -> io::Result<Self> {
        static FILES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let logs = dir.join("logs");
        std::fs::create_dir_all(&logs)?;
        let next = FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = logs.join(format!("host-{next}.log"));
        let file = std::fs::File::create(&path)?;
        Ok(Self { min_level, sink: Mutex::new(Sink::File(path, file)) })
    }

    /// Returns the path of the log file.
    #[cfg(test)]
    pub fn path(&self) -> PathBuf {
        match &*self.sink.lock().unwrap() {
            Sink::File(path, _) => path.clone(),
            Sink::Stderr => PathBuf::new(),
        }
    }

    /// Writes a single sanitized log line if `level >= min_level`. A line that stderr does not
    /// take at once is dropped. Never pass secrets or raw user payloads.
    pub fn log(&self, level: LogLevel, message: &str) {
        if level < self.min_level {
            return;
        }
        let line = line(level, message);
        let Ok(sink) = self.sink.lock() else { return };
        match &*sink {
            Sink::Stderr => write_without_waiting(io::stderr(), &line),
            #[cfg(test)]
            Sink::File(_, file) => {
                let _ = (&*file).write_all(line.as_bytes());
            }
        }
    }
}

fn line(level: LogLevel, message: &str) -> String {
    let ts = rfc3339_utc(SystemTime::now());
    let message: String = message.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect();
    let mut line = format!("{ts} level={} msg={message}", level.as_str());
    let mut end = line.len().min(LINE_MAX - 1);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line.truncate(end);
    line.push('\n');
    line
}

/// A request and an exit never wait for whoever reads stderr: a supervisor that stopped reading
/// would hold up both, and with the exit the data directory lock.
fn write_without_waiting(mut out: impl Write + AsFd, line: &str) {
    const NOW: Timespec = Timespec { tv_sec: 0, tv_nsec: 0 };
    let ready = poll(&mut [PollFd::new(&out, PollFlags::OUT)], Some(&NOW));
    if ready.is_ok_and(|ready| ready > 0) {
        let _ = out.write_all(line.as_bytes());
    }
}

#[cfg(test)]
#[path = "tests/log.rs"]
mod tests;
