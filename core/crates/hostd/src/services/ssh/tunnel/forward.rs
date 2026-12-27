//! One loopback listener and the connections copying through it (SSH-08).

use std::sync::Arc;
use std::time::Duration;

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

/// The client a forward opens its channels on; `None` while there is none.
pub(super) type Current = watch::Receiver<Option<Arc<Client>>>;

pub(super) struct Listen {
    pub(super) listener: TcpListener,
    pub(super) host: Arc<str>,
    pub(super) port: u16,
    pub(super) current: Current,
    /// The connections of the configuration, across its forwards.
    pub(super) channels: Arc<Semaphore>,
    pub(super) stop: CancellationToken,
}

/// Accepts until the forward is stopped; the listener and every connection end with it.
pub(super) async fn run(listen: Listen) {
    let Listen { listener, host, port, current, channels, stop } = listen;
    let mut pipes = JoinSet::new();
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            Some(_) = pipes.join_next() => {}
            accepted = listener.accept() => {
                let Ok((local, _)) = accepted else { break };
                let client = current.borrow().clone();
                // Without a client, or beyond the limit, the connection is closed at once.
                if let (Some(client), Ok(permit)) = (client, Arc::clone(&channels).try_acquire_owned()) {
                    pipes.spawn(pipe(client, local, Arc::clone(&host), port, permit));
                }
            }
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
