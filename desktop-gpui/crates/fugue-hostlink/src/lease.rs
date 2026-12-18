//! The background lease (FUG-398), ported from the `APP_BACKGROUND` link of `desktop/src/hostlink/agent.ts`: a
//! second connection that says `ClientKind::AppBackground` in its `Hello` and is held open, so the host stays
//! alive after the last window closes. It has its own thread and runtime and reconnects with a growing delay
//! (500 ms, doubling to 10 s) until it is dropped. It never reads or writes anything else.

use std::io;
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use super::client::HostClient;
use super::error::LinkError;
use super::pb::host::ClientKind;

const RETRY_BASE: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(10);

/// The delay before the `attempt`th retry (0-based): 500 ms doubling, capped at 10 s.
pub fn retry_delay(attempt: u32) -> Duration {
    RETRY_MAX.min(RETRY_BASE * 2u32.pow(attempt.min(5)))
}

/// Holds the lease while it lives. Dropping it closes the connection and ends its thread.
pub struct BackgroundLease {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl BackgroundLease {
    /// `active` is cleared when the lease gives up for good (an untrusted host or a version mismatch).
    pub fn start(active: std::sync::Arc<std::sync::atomic::AtomicBool>) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let (stop, stopped) = channel::<()>();
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        // Bridges the std channel to the runtime: a send or a drop of `stop` cancels the loop.
        let bridge = std::thread::Builder::new().name("hostlink-bg-stop".into()).spawn(move || {
            let _ = stopped.recv();
            let _ = cancel_tx.send(());
        })?;
        let thread = std::thread::Builder::new().name("hostlink-bg".into()).spawn(move || {
            runtime.block_on(async move {
                let mut attempt = 0u32;
                loop {
                    let connected = tokio::select! {
                        result = HostClient::connect_as(ClientKind::AppBackground) => result,
                        _ = &mut cancel_rx => return,
                    };
                    match connected {
                        Ok((client, _)) => {
                            attempt = 0;
                            tokio::select! {
                                () = client.closed() => {}
                                _ = &mut cancel_rx => return,
                            }
                        }
                        // The host refused us or is untrusted: retrying cannot help.
                        Err(LinkError::Untrusted(_) | LinkError::VersionMismatch { .. }) => {
                            active.store(false, std::sync::atomic::Ordering::SeqCst);
                            let _ = cancel_rx.await;
                            return;
                        }
                        Err(_) => {}
                    }
                    let delay = retry_delay(attempt);
                    attempt = attempt.saturating_add(1);
                    tokio::select! {
                        () = tokio::time::sleep(delay) => {}
                        _ = &mut cancel_rx => return,
                    }
                }
            });
            drop(bridge);
        })?;
        Ok(Self { stop: Some(stop), thread: Some(thread) })
    }
}

impl Drop for BackgroundLease {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            // The loop sees the cancel at its next await; the join is short and keeps shutdown ordered.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_retry_delay_doubles_to_ten_seconds() {
        let secs: Vec<u128> = (0..8).map(|n| retry_delay(n).as_millis()).collect();
        assert_eq!(secs, vec![500, 1000, 2000, 4000, 8000, 10_000, 10_000, 10_000]);
    }
}
