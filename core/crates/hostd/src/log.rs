//! The host's log: one line a message on stderr, where the Go host writes its own. Whoever starts
//! the host decides where that goes; the desktop gives it `<data_dir>/logs/host-<n>.log`, which
//! the host then rotates by itself (`log_file`).

use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use fugue_platform::clock::rfc3339_utc;
use rustix::event::{poll, PollFd, PollFlags, Timespec};

use crate::config::LogLevel;
use crate::log_file::Rotating;

/// The longest line, newline included.
const LINE_MAX: usize = 4096;

/// The platform's `PIPE_BUF`, the most one write gives stderr: a pipe `poll` calls writable may
/// have no more room than this, and a longer write would wait for the reader.
const PIPE_BUF: usize = if cfg!(target_os = "macos") { 512 } else { 4096 };

enum Sink {
    /// `cut`: the last line that got out lost its end.
    Stderr { cut: bool },
    /// Stderr is a log file of the data directory.
    Files(Rotating),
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
    #[cfg(test)]
    pub fn stderr(min_level: LogLevel) -> Self {
        Self { min_level, sink: Mutex::new(Sink::Stderr { cut: false }) }
    }

    /// The logger of a host: onto stderr, rotated when that is a log file under `data_dir`.
    pub fn for_host(min_level: LogLevel, data_dir: &Path, uid: u32) -> Self {
        let sink = match Rotating::adopt(data_dir, uid, io::stderr().as_fd()) {
            Some(files) => Sink::Files(files),
            None => Sink::Stderr { cut: false },
        };
        Self { min_level, sink: Mutex::new(sink) }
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
            _ => PathBuf::new(),
        }
    }

    /// Writes a single sanitized log line if `level >= min_level`. A line, or the rest of one, that
    /// stderr does not take at once is dropped. Never pass secrets or raw user payloads.
    pub fn log(&self, level: LogLevel, message: &str) {
        if level < self.min_level {
            return;
        }
        let line = line(level, message);
        let Ok(mut sink) = self.sink.lock() else { return };
        match &mut *sink {
            Sink::Stderr { cut } => write_line(io::stderr(), line, PIPE_BUF, cut),
            Sink::Files(files) => files.write(line.as_bytes()),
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

/// Writes `line` as far as `out` takes it. After a line that was cut, it starts on a line of its own.
fn write_line(out: impl Write + AsFd, mut line: String, piece: usize, cut: &mut bool) {
    if *cut {
        line.insert(0, '\n');
    }
    let written = write_without_waiting(out, line.as_bytes(), piece);
    if written > 0 {
        *cut = written < line.len();
    }
}

/// A request and an exit never wait for whoever reads stderr: a supervisor that stopped reading
/// would hold up both, and with the exit the data directory lock. So `text` goes out in pieces of
/// at most `piece`, each only when `out` is writable, and the rest is dropped. Says how much went.
fn write_without_waiting(mut out: impl Write + AsFd, text: &[u8], piece: usize) -> usize {
    const NOW: Timespec = Timespec { tv_sec: 0, tv_nsec: 0 };
    let mut written = 0;
    for part in text.chunks(piece) {
        let ready = poll(&mut [PollFd::new(&out, PollFlags::OUT)], Some(&NOW));
        if !ready.is_ok_and(|ready| ready > 0) || out.write_all(part).is_err() {
            break;
        }
        written += part.len();
    }
    written
}

#[cfg(test)]
#[path = "tests/log.rs"]
mod tests;
