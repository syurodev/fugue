//! The stdio transport of the server. A task reads the vendor's lines and another writes the replies, so
//! the end of the input is seen while a request is being answered and no reply is left half written.
//!
//! Requests are renumbered with the bridge's own ids, so a vendor that reuses an id still gets every answer.
//! At most [`MAX_UNANSWERED`] requests are accepted and not yet written back; past that the input is not
//! read, which bounds what a vendor that stops reading stdout can make the bridge hold. Its closing of the
//! input is still seen then.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rmcp::model::{ClientJsonRpcMessage, ClientNotification, ClientRequest, JsonRpcMessage, RequestId, ServerJsonRpcMessage};
use rmcp::transport::Transport;
use rmcp::RoleServer;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

use crate::hangup::stdin_closed;
use crate::input::{read_line, End, InputState, Line};
use crate::message::{parse, Parsed};

pub const MAX_UNANSWERED: usize = 128;
/// How long the vendor may take no byte of an answer before the bridge, its input closed, gives up on it.
const STALL: Duration = Duration::from_secs(1);
/// The most handed to stdout at once, so that a slow vendor is seen to be taking a long answer.
const WRITE_CHUNK: usize = 16 << 10;

/// A request not answered yet.
struct Unanswered {
    vendor: RequestId,
    /// `initialize` may not be cancelled (MCP lifecycle): it is always answered.
    cancellable: bool,
    place: OwnedSemaphorePermit,
}

/// The requests not answered yet, by the bridge's id.
type Pending = Arc<Mutex<HashMap<i64, Unanswered>>>;

/// A reply line and the place it holds until it is written.
type Reply = (Vec<u8>, Option<OwnedSemaphorePermit>);

fn lock(pending: &Pending) -> MutexGuard<'_, HashMap<i64, Unanswered>> {
    pending.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
struct Replies(mpsc::UnboundedSender<Reply>);

impl Replies {
    /// Unbounded in itself: every queued reply holds one of the [`MAX_UNANSWERED`] places.
    fn push(&self, message: &ServerJsonRpcMessage, place: Option<OwnedSemaphorePermit>) -> io::Result<()> {
        let mut line = serde_json::to_vec(message).map_err(io::Error::from)?;
        line.push(b'\n');
        self.0.send((line, place)).map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

pub struct VendorTransport {
    inbound: mpsc::Receiver<ClientJsonRpcMessage>,
    replies: Replies,
    pending: Pending,
    state: InputState,
}

/// The two tasks behind a [`VendorTransport`].
pub struct Tasks {
    reader: JoinHandle<()>,
    /// Ends once the reader and the transport are gone and everything queued is written.
    writer: JoinHandle<()>,
    written: Arc<AtomicU64>,
}

impl Tasks {
    /// Stops reading and waits for the queued answers for as long as the vendor takes them. False when it
    /// stopped taking them and some are lost.
    pub async fn finish(self) -> bool {
        self.reader.abort();
        unless_stalled(&self.written, self.writer, || true).await.is_some()
    }
}

/// The output of `future`, or `None` once nothing has been written for [`STALL`] and `give_up` agrees.
async fn unless_stalled<F: Future>(written: &AtomicU64, future: F, give_up: impl Fn() -> bool) -> Option<F::Output> {
    let mut future = std::pin::pin!(future);
    loop {
        let before = written.load(Ordering::Relaxed);
        match tokio::time::timeout(STALL, &mut future).await {
            Ok(output) => return Some(output),
            Err(_) if written.load(Ordering::Relaxed) == before && give_up() => return None,
            Err(_) => {}
        }
    }
}

pub fn start<R, W>(input: R, output: W) -> (VendorTransport, InputState, Tasks)
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let (end, seen) = watch::channel(End::Open);
    let end = Arc::new(end);
    let (reply, queued) = mpsc::unbounded_channel();
    let (forward, inbound) = mpsc::channel(1);
    let pending = Pending::default();
    let replies = Replies(reply);
    let places = Arc::new(Semaphore::new(MAX_UNANSWERED));
    let written = Arc::new(AtomicU64::new(0));
    let reader = Reader {
        replies: replies.clone(),
        pending: Arc::clone(&pending),
        forward,
        places,
        written: Arc::clone(&written),
        end: Arc::clone(&end),
    };
    let tasks = Tasks {
        reader: tokio::spawn(reader.run(BufReader::new(input))),
        writer: tokio::spawn(write(output, queued, end, Arc::clone(&written))),
        written,
    };
    let state = InputState(seen);
    (VendorTransport { inbound, replies, pending, state: state.clone() }, state, tasks)
}

async fn write<W: AsyncWrite + Unpin>(
    mut output: W,
    mut queued: mpsc::UnboundedReceiver<Reply>,
    end: Arc<watch::Sender<End>>,
    written: Arc<AtomicU64>,
) {
    while let Some((line, _place)) = queued.recv().await {
        if write_line(&mut output, &line, &written).await.is_err() {
            // Also after a closed input: the vendor did not get what it was owed.
            end.send_if_modified(|end| {
                let first = matches!(*end, End::Open | End::Closed);
                if first {
                    *end = End::Unwritable;
                }
                first
            });
            return;
        }
    }
}

async fn write_line<W: AsyncWrite + Unpin>(output: &mut W, line: &[u8], written: &AtomicU64) -> io::Result<()> {
    for chunk in line.chunks(WRITE_CHUNK) {
        output.write_all(chunk).await?;
        written.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    output.flush().await
}

/// Records how the input ended. A failure of stdout is never replaced.
fn input_ended(end: &watch::Sender<End>, ended: End) {
    end.send_if_modified(|end| {
        let changed = *end != End::Unwritable && *end != ended;
        if changed {
            *end = ended;
        }
        changed
    });
}

struct Reader {
    replies: Replies,
    pending: Pending,
    forward: mpsc::Sender<ClientJsonRpcMessage>,
    places: Arc<Semaphore>,
    written: Arc<AtomicU64>,
    end: Arc<watch::Sender<End>>,
}

/// Why the reader takes no more lines.
enum Stop {
    /// The vendor closed the input while a request waited for a place.
    InputClosed,
    /// Nothing reads what is forwarded or queued.
    Gone,
}

impl Reader {
    async fn run<R: AsyncRead + Unpin>(self, mut input: BufReader<R>) {
        let mut line = Vec::new();
        let mut own_id = 0;
        let ended = loop {
            match read_line(&mut input, &mut line).await {
                Ok(Line::Full) => {}
                Ok(Line::Oversized) => break End::Oversized,
                Ok(Line::Eof) | Err(_) => break End::Closed,
            }
            own_id += 1;
            // Bytes that are not UTF-8 are replaced, as the Go bridge's decoder does.
            match self.accept(parse(&String::from_utf8_lossy(&line), own_id), own_id).await {
                Ok(()) => {}
                Err(Stop::InputClosed) => break End::Closed,
                Err(Stop::Gone) => return,
            }
        };
        input_ended(&self.end, ended);
    }

    /// A place for one more request. A closed input ends the wait only once the vendor takes no more
    /// answers: one that closes early and still reads gets every answer.
    async fn place(&self) -> Result<OwnedSemaphorePermit, Stop> {
        let place = Arc::clone(&self.places).acquire_owned();
        match unless_stalled(&self.written, place, stdin_closed).await {
            Some(place) => place.map_err(|_| Stop::Gone),
            None => Err(Stop::InputClosed),
        }
    }

    /// The server takes nothing while it answers `initialize`. A closed input then cancels what waits for
    /// the host, and every request already written is still answered.
    async fn forward(&self, message: ClientJsonRpcMessage) -> Result<(), Stop> {
        let mut sent = std::pin::pin!(self.forward.send(message));
        let sent = match unless_stalled(&self.written, &mut sent, stdin_closed).await {
            Some(sent) => sent,
            None => {
                input_ended(&self.end, End::Closed);
                sent.await
            }
        };
        sent.map_err(|_| Stop::Gone)
    }

    async fn accept(&self, parsed: Parsed, own_id: i64) -> Result<(), Stop> {
        match parsed {
            Parsed::Ignore => Ok(()),
            Parsed::Reject { id, error } => {
                let place = self.place().await?;
                self.replies.push(&ServerJsonRpcMessage::error(error, id), Some(place)).map_err(|_| Stop::Gone)
            }
            Parsed::Request { vendor, message } => {
                let place = self.place().await?;
                let cancellable =
                    !matches!(&message, JsonRpcMessage::Request(r) if matches!(r.request, ClientRequest::InitializeRequest(_)));
                lock(&self.pending).insert(own_id, Unanswered { vendor, cancellable, place });
                self.forward(message).await
            }
            Parsed::Notification(message) => self.notify(message).await,
        }
    }

    /// A cancellation names the vendor's id: it is rewritten to the bridge's, once for every request
    /// that used it. Their answers are never written, so their places are given back here.
    async fn notify(&self, mut message: ClientJsonRpcMessage) -> Result<(), Stop> {
        let JsonRpcMessage::Notification(notification) = &mut message else { return Ok(()) };
        let ClientNotification::CancelledNotification(cancelled) = &mut notification.notification else {
            return self.forward(message).await;
        };
        let Some(vendor) = cancelled.params.request_id.clone() else { return Ok(()) };
        let own: Vec<i64> = {
            let mut pending = lock(&self.pending);
            let named = |request: &Unanswered| request.cancellable && request.vendor == vendor;
            let own: Vec<i64> = pending.iter().filter(|(_, request)| named(request)).map(|(own, _)| *own).collect();
            own.iter().for_each(|own| drop(pending.remove(own)));
            own
        };
        for id in own {
            let mut renumbered = message.clone();
            if let JsonRpcMessage::Notification(notification) = &mut renumbered {
                if let ClientNotification::CancelledNotification(cancelled) = &mut notification.notification {
                    cancelled.params.request_id = Some(RequestId::Number(id));
                }
            }
            self.forward(renumbered).await?;
        }
        Ok(())
    }
}

impl VendorTransport {
    /// Gives a reply the vendor's id and queues it. A request that was cancelled gets none.
    fn answer(&self, mut message: ServerJsonRpcMessage) -> io::Result<()> {
        let id = match &mut message {
            JsonRpcMessage::Response(response) => &mut response.id,
            JsonRpcMessage::Error(error) => match &mut error.id {
                Some(id) => id,
                None => return self.replies.push(&message, None),
            },
            _ => return self.replies.push(&message, None),
        };
        let RequestId::Number(own) = *id else { return Ok(()) };
        let Some(Unanswered { vendor, place, .. }) = lock(&self.pending).remove(&own) else { return Ok(()) };
        *id = vendor;
        self.replies.push(&message, Some(place))
    }
}

impl Transport<RoleServer> for VendorTransport {
    type Error = io::Error;

    fn send(&mut self, item: ServerJsonRpcMessage) -> impl std::future::Future<Output = io::Result<()>> + Send + 'static {
        std::future::ready(self.answer(item))
    }

    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        tokio::select! {
            biased;
            () = self.state.unwritable() => None,
            message = self.inbound.recv() => message,
        }
    }

    async fn close(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rmcp::model::ErrorData;
    use tokio::io::duplex;

    use super::*;

    fn some_reply() -> ServerJsonRpcMessage {
        ServerJsonRpcMessage::error(ErrorData::internal_error("x", None), None)
    }

    #[tokio::test]
    async fn a_failed_stdout_is_not_replaced_by_the_input_closing() {
        let (mut vendor, input) = duplex(64);
        let (output, gone) = duplex(64);
        drop(gone);
        let (mut transport, state, tasks) = start(input, output);
        transport.send(some_reply()).await.unwrap();
        // The writer ends on the failed write.
        tasks.writer.await.unwrap();
        assert_eq!(state.end(), End::Unwritable);
        vendor.shutdown().await.unwrap();
        tasks.reader.await.unwrap();
        assert_eq!(state.end(), End::Unwritable);
    }

    #[tokio::test]
    async fn a_stdout_that_fails_after_the_input_closed_is_still_recorded() {
        let (vendor, input) = duplex(64);
        let (output, gone) = duplex(64);
        drop((vendor, gone));
        let (mut transport, state, tasks) = start(input, output);
        tasks.reader.await.unwrap();
        assert_eq!(state.end(), End::Closed);
        transport.send(some_reply()).await.unwrap();
        tasks.writer.await.unwrap();
        assert_eq!(state.end(), End::Unwritable);
    }
}
