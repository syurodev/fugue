//! Background mode, ported from `BackgroundController` in `desktop/src/main/background.ts`: while the
//! `background.enabled` marker exists the app holds the single-owner lock and the lease (a second connection that
//! says `APP_BACKGROUND`), so the host stays alive after the last window closes. The marker is polled every 500 ms
//! on a thread; removing it releases the lease and the lock. `sync` is the whole rule and is tested alone.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use fugue_hostlink::BackgroundLease;

use super::background_lock::{is_background_enabled, set_enabled, try_acquire_lock, BackgroundLock, LockError};
use super::error::StartError;
use super::private::uid;

const POLL: Duration = Duration::from_millis(500);

/// Turns background mode on or off for the data directory (the `--background-on` and `--background-off` switches).
pub fn set_background_enabled(data_dir: &Path, enabled: bool) -> Result<(), StartError> {
    set_enabled(data_dir, enabled, uid())
}

/// Whether the background marker is set for `data_dir`, judged as the lease judges it: a marker that is not private is an error.
pub fn background_marker_enabled(data_dir: &Path) -> Result<bool, StartError> {
    is_background_enabled(data_dir, uid())
}

/// What `sync` needs; tests give it a made-up one.
pub trait Machine {
    fn enabled(&mut self) -> bool;
    /// Takes the lock and starts the lease. `false` when another process owns it or it could not start.
    fn acquire(&mut self) -> bool;
    fn release(&mut self);
}

/// One step of the rule: acquire when the marker appears, release when it goes. Returns whether the lease is held.
pub fn sync(held: bool, machine: &mut dyn Machine) -> bool {
    match (machine.enabled(), held) {
        (true, false) => machine.acquire(),
        (false, true) => {
            machine.release();
            false
        }
        (_, held) => held,
    }
}

struct Real {
    data_dir: PathBuf,
    held: Option<(BackgroundLock, BackgroundLease)>,
    active: Arc<AtomicBool>,
}

impl Machine for Real {
    fn enabled(&mut self) -> bool {
        // A marker that is not private is the same as no marker: nothing is held on a path that cannot be trusted.
        is_background_enabled(&self.data_dir, uid()).unwrap_or(false)
    }
    fn acquire(&mut self) -> bool {
        let lock = match try_acquire_lock(&self.data_dir) {
            Ok(lock) => lock,
            Err(LockError::Owned | LockError::Untrusted(_)) => return false,
        };
        // Set before the lease starts: the lease clears it if it gives up, and must not lose a race with this.
        self.active.store(true, Ordering::SeqCst);
        match BackgroundLease::start(Arc::clone(&self.active)) {
            Ok(lease) => {
                self.held = Some((lock, lease));
                true
            }
            Err(_) => {
                self.active.store(false, Ordering::SeqCst);
                false
            }
        }
    }
    fn release(&mut self) {
        self.active.store(false, Ordering::SeqCst);
        // The lease first, so the host sees the connection end before the lock is free.
        if let Some((lock, lease)) = self.held.take() {
            drop(lease);
            drop(lock);
        }
    }
}

/// Runs the controller on its own thread until dropped.
pub struct Background {
    active: Arc<AtomicBool>,
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Background {
    pub fn start(data_dir: PathBuf) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = channel::<()>();
        let mut machine = Real { data_dir, held: None, active: Arc::clone(&active) };
        let thread = std::thread::Builder::new()
            .name("background".into())
            .spawn(move || {
                let mut held = false;
                loop {
                    held = sync(held, &mut machine);
                    match stopped.recv_timeout(POLL) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                machine.release();
            })
            .ok();
        Self { active, stop: Some(stop), thread }
    }

    /// Whether this app holds the lease now: when it does, closing the last window must not quit the app.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn active_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.active)
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        enabled: bool,
        acquirable: bool,
        calls: Vec<&'static str>,
    }

    impl Machine for Fake {
        fn enabled(&mut self) -> bool {
            self.enabled
        }
        fn acquire(&mut self) -> bool {
            self.calls.push("acquire");
            self.acquirable
        }
        fn release(&mut self) {
            self.calls.push("release");
        }
    }

    fn fake(enabled: bool, acquirable: bool) -> Fake {
        Fake { enabled, acquirable, calls: vec![] }
    }

    #[test]
    fn the_lease_follows_the_marker() {
        let mut m = fake(true, true);
        assert!(sync(false, &mut m));
        assert!(sync(true, &mut m), "still on: nothing happens");
        m.enabled = false;
        assert!(!sync(true, &mut m));
        assert!(!sync(false, &mut m));
        assert_eq!(m.calls, vec!["acquire", "release"]);
    }

    #[test]
    fn a_lock_owned_elsewhere_means_no_lease_and_another_try_later() {
        let mut m = fake(true, false);
        assert!(!sync(false, &mut m));
        m.acquirable = true;
        assert!(sync(false, &mut m));
        assert_eq!(m.calls, vec!["acquire", "acquire"]);
    }

    #[test]
    fn no_marker_and_no_lease_does_nothing() {
        let mut m = fake(false, true);
        assert!(!sync(false, &mut m));
        assert!(m.calls.is_empty());
    }
}
