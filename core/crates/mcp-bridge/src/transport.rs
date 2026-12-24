//! The stdio transport of the server. A task reads the vendor's lines and another writes the replies, so
//! the end of the input is seen while a request is being answered and no reply is left half written.
//!
//! Requests are renumbered with the bridge's own ids, so a vendor that reuses an id still gets every answer.
//! At most [`MAX_UNANSWERED`] requests are accepted and not yet written back; past that the input is not
//! read, which bounds what a vendor that stops reading stdout can make the bridge hold.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rmcp::model::{ClientJsonRpcMessage, ClientNotification, JsonRpcMessage, RequestId, ServerJsonRpcMessage};
use rmcp::transport::Transport;
use rmcp::RoleServer;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

use crate::input::{read_line, End, InputState, Line};
use crate::message::{parse, Parsed};

pub const MAX_UNANSWERED: usize = 128;

/// The vendor's id of each request not answered yet, by the bridge's id.
type Pending = Arc<Mutex<HashMap<i64, (RequestId, OwnedSemaphorePermit)>>>;

/// A reply line and the place it holds until it is written.
type Reply = (Vec<u8>, Option<OwnedSemaphorePermit>);

fn lock(pending: &Pending) -> MutexGuard<'_, HashMap<i64, (RequestId, OwnedSemaphorePermit)>> {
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
    pub reader: JoinHandle<()>,
    /// Ends once the reader and the transport are gone and everything queued is written.
    pub writer: JoinHandle<()>,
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
    let reader =
        Reader { replies: replies.clone(), pending: Arc::clone(&pending), forward, places: Arc::new(Semaphore::new(MAX_UNANSWERED)) };
    let tasks = Tasks {
        reader: tokio::spawn(reader.run(BufReader::new(input), Arc::clone(&end))),
        writer: tokio::spawn(write(output, queued, end)),
    };
    let state = InputState(seen);
    (VendorTransport { inbound, replies, pending, state: state.clone() }, state, tasks)
}

async fn write<W: AsyncWrite + Unpin>(mut output: W, mut queued: mpsc::UnboundedReceiver<Reply>, end: Arc<watch::Sender<End>>) {
    while let Some((line, _place)) = queued.recv().await {
        if output.write_all(&line).await.is_err() || output.flush().await.is_err() {
            end.send_if_modified(|end| {
                let open = *end == End::Open;
                if open {
                    *end = End::Unwritable;
                }
                open
            });
            return;
        }
    }
}

struct Reader {
    replies: Replies,
    pending: Pending,
    forward: mpsc::Sender<ClientJsonRpcMessage>,
    places: Arc<Semaphore>,
}

impl Reader {
    async fn run<R: AsyncRead + Unpin>(self, mut input: BufReader<R>, end: Arc<watch::Sender<End>>) {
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
            if !self.accept(parse(&String::from_utf8_lossy(&line), own_id), own_id).await {
                return;
            }
        };
        end.send_replace(ended);
    }

    /// False once nothing reads what is forwarded.
    async fn accept(&self, parsed: Parsed, own_id: i64) -> bool {
        match parsed {
            Parsed::Ignore => true,
            Parsed::Reject { id, error } => {
                let Ok(place) = Arc::clone(&self.places).acquire_owned().await else { return false };
                self.replies.push(&ServerJsonRpcMessage::error(error, id), Some(place)).is_ok()
            }
            Parsed::Request { vendor, message } => {
                let Ok(place) = Arc::clone(&self.places).acquire_owned().await else { return false };
                lock(&self.pending).insert(own_id, (vendor, place));
                self.forward.send(message).await.is_ok()
            }
            Parsed::Notification(message) => self.notify(message).await,
        }
    }

    /// A cancellation names the vendor's id: it is rewritten to the bridge's, once for every request
    /// that used it. Their answers are never written, so their places are given back here.
    async fn notify(&self, mut message: ClientJsonRpcMessage) -> bool {
        let JsonRpcMessage::Notification(notification) = &mut message else { return true };
        let ClientNotification::CancelledNotification(cancelled) = &mut notification.notification else {
            return self.forward.send(message).await.is_ok();
        };
        let Some(vendor) = cancelled.params.request_id.clone() else { return true };
        let own: Vec<i64> = {
            let mut pending = lock(&self.pending);
            let own: Vec<i64> = pending.iter().filter(|(_, (id, _))| *id == vendor).map(|(own, _)| *own).collect();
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
            if self.forward.send(renumbered).await.is_err() {
                return false;
            }
        }
        true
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
        let Some((vendor, place)) = lock(&self.pending).remove(&own) else { return Ok(()) };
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
