//! One loopback listener and the connections copying through it (SSH-08).

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use rustix::io::Errno;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::services::ssh::client::{Client, DIAL_TIMEOUT};

/// A local reader that takes nothing for this long loses its connection. Until then the data
/// waiting for it holds up the whole client, so the time is shorter than the keepalive interval.
pub(super) const STALL: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(20) };
const BUFFER: usize = 32 * 1024;
/// The wait after an accept that failed, so that a lack of descriptors is not a busy loop.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// The client a forward opens its channels on; `None` while there is none.
pub(super) type Current = watch::Receiver<Option<Arc<Client>>>;

/// Where a forward takes its connections from: the listener, or a test's stand-in.
pub(super) trait Accept: Send + Sync + 'static {
    fn accept(&self) -> impl Future<Output = io::Result<TcpStream>> + Send;
}

impl Accept for TcpListener {
    async fn accept(&self) -> io::Result<TcpStream> {
        TcpListener::accept(self).await.map(|(stream, _)| stream)
    }
}

/// Whether no accept on the same listener can succeed any more.
fn unusable(error: &io::Error) -> bool {
    matches!(error.raw_os_error().map(Errno::from_raw_os_error), Some(Errno::BADF | Errno::INVAL | Errno::NOTSOCK))
}

pub(super) struct Listen<L = TcpListener> {
    pub(super) listener: L,
    pub(super) host: Arc<str>,
    pub(super) port: u16,
    pub(super) current: Current,
    /// The connections of the configuration, across its forwards.
    pub(super) channels: Arc<Semaphore>,
    pub(super) stop: CancellationToken,
}

/// Accepts until the forward is stopped; the listener and every connection end with it.
pub(super) async fn run<L: Accept>(listen: Listen<L>) {
    let Listen { listener, host, port, current, channels, stop } = listen;
    let mut pipes = JoinSet::new();
    let mut listener = Some(listener);
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            Some(_) = pipes.join_next() => {}
            accepted = async { listener.as_ref()?.accept().await.into() }, if listener.is_some() => match accepted {
                Some(Ok(local)) => {
                    let client = current.borrow().clone();
                    // Without a client, or beyond the limit, the connection is closed at once.
                    if let (Some(client), Ok(permit)) = (client, Arc::clone(&channels).try_acquire_owned()) {
                        pipes.spawn(pipe(client, local, Arc::clone(&host), port, permit));
                    }
                }
                // Nothing more comes in; what copies goes on until the forward is stopped.
                Some(Err(error)) if unusable(&error) => listener = None,
                Some(Err(_)) => tokio::select! {
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(ACCEPT_RETRY) => {}
                },
                None => {}
            },
        }
    }
    pipes.shutdown().await;
}

/// Opens a channel and copies both ways until either side ends.
async fn pipe(client: Arc<Client>, local: TcpStream, host: Arc<str>, port: u16, permit: OwnedSemaphorePermit) {
    let ended = client.ended();
    let (answer, opened) = oneshot::channel();
    // In a task of its own: an open that nobody waits for any more still has to be closed. It
    // keeps the permit until the server answers, so unanswered opens count against the limit.
    tokio::spawn(async move {
        let channel = client.open_direct(&host, port).await;
        if let Err((Ok(late), _permit)) = answer.send((channel, permit)) {
            let _ = late.close().await;
        }
    });
    let Ok(Ok((Ok(channel), _permit))) = tokio::time::timeout(DIAL_TIMEOUT, opened).await else { return };
    let (local_read, local_write) = local.into_split();
    let (remote_read, remote_write) = tokio::io::split(channel.into_stream());
    tokio::select! {
        () = ended.cancelled() => {}
        () = copy(remote_read, local_write, Some(STALL)) => {}
        () = copy(local_read, remote_write, None) => {}
    }
}

/// Copies until the reader ends, either side fails, or a write is not taken within `stall`.
pub(super) async fn copy(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin, stall: Option<Duration>) {
    let mut buffer = vec![0; BUFFER];
    while let Ok(read @ 1..) = from.read(&mut buffer).await {
        let write = async {
            to.write_all(&buffer[..read]).await?;
            to.flush().await
        };
        let written = match stall {
            Some(stall) => tokio::time::timeout(stall, write).await.ok(),
            None => Some(write.await),
        };
        if !matches!(written, Some(Ok(()))) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::SocketAddr;
    use std::sync::{Arc, Mutex};

    use rustix::io::Errno;
    use tokio::io::AsyncReadExt;
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::{watch, Semaphore};
    use tokio::task::JoinHandle;
    use tokio_util::sync::CancellationToken;

    use super::{run, Accept, Listen};

    /// A listener whose first accept fails.
    struct Failing {
        first: Mutex<Option<Errno>>,
        listener: TcpListener,
    }

    impl Accept for Failing {
        async fn accept(&self) -> io::Result<TcpStream> {
            let first = self.first.lock().unwrap().take();
            match first {
                Some(errno) => Err(errno.into()),
                None => Accept::accept(&self.listener).await,
            }
        }
    }

    async fn forward(first: Errno) -> (SocketAddr, CancellationToken, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let stop = CancellationToken::new();
        let listen = Listen {
            listener: Failing { first: Mutex::new(Some(first)), listener },
            host: "host.test".into(),
            port: 1,
            current: watch::channel(None).1,
            channels: Arc::new(Semaphore::new(1)),
            stop: stop.clone(),
        };
        (address, stop, tokio::spawn(run(listen)))
    }

    #[tokio::test]
    async fn an_accept_that_fails_does_not_end_the_forward() {
        let (address, stop, running) = forward(Errno::MFILE).await;
        // Without a client a connection that is accepted is closed, which is read as its end.
        for _ in 0..2 {
            let mut stream = TcpStream::connect(address).await.unwrap();
            assert_eq!(stream.read(&mut [0; 1]).await.unwrap(), 0);
        }
        stop.cancel();
        running.await.unwrap();
    }

    #[tokio::test]
    async fn an_unusable_listener_takes_nothing_more_and_the_forward_waits_for_its_stop() {
        let (address, stop, running) = forward(Errno::BADF).await;
        while TcpStream::connect(address).await.is_ok() {
            tokio::task::yield_now().await;
        }
        assert!(!running.is_finished());
        stop.cancel();
        running.await.unwrap();
    }
}
