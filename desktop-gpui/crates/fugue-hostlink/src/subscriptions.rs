//! The subscription manager: follows many topics at once over one connection, one task per topic. Each
//! topic resumes from its cursor in the `Router` (which outlives the connection), backs off by the
//! router's schedule, and stops for good on a refusal that retrying cannot fix. A message the UI queue
//! could not take makes that topic, and only that topic, read again from a snapshot.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use tokio::task::JoinHandle;

use super::client::HostClient;
use super::error::LinkError;
use super::pb::host::SubscribeResponse;
use super::router::{Backoff, Cursor, Observed, Router};
use super::transport::ServerStream;

/// What a topic's consumer wants next.
#[derive(Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    /// An item was dropped: read the topic again from a fresh snapshot.
    Resync,
    Stop,
}

/// Where subscriptions come from: the host, or a script in a test.
pub trait Source: Clone + Send + Sync + 'static {
    type Events: Events;
    fn open(&self, topic: &str, cursor: Option<&Cursor>) -> impl Future<Output = Result<Self::Events, LinkError>> + Send;
}

/// One open subscription.
pub trait Events: Send + 'static {
    fn next(&mut self) -> impl Future<Output = Result<Option<SubscribeResponse>, LinkError>> + Send;
}

impl Source for HostClient {
    type Events = ServerStream<SubscribeResponse>;
    async fn open(&self, topic: &str, cursor: Option<&Cursor>) -> Result<Self::Events, LinkError> {
        self.subscribe(topic, cursor).await
    }
}

impl Events for ServerStream<SubscribeResponse> {
    async fn next(&mut self) -> Result<Option<SubscribeResponse>, LinkError> {
        ServerStream::next(self).await
    }
}

/// What a topic does with its messages. `on_resync` runs before the topic is read again after a drop or a
/// host demand to resync. The host's snapshot holds only open items, so what was lost (a closed item, a
/// moved sequence) is recovered by the owner reading the newest page again.
pub struct Handler {
    pub on_message: Box<dyn Fn(SubscribeResponse) -> Flow + Send>,
    pub on_resync: Box<dyn Fn() + Send>,
    /// Runs once a stream is open again after an earlier one: what was published in between and is not journaled
    /// is lost.
    pub on_reopen: Box<dyn Fn() + Send>,
}

impl Handler {
    pub fn new(on_message: impl Fn(SubscribeResponse) -> Flow + Send + 'static, on_resync: impl Fn() + Send + 'static) -> Self {
        Self { on_message: Box::new(on_message), on_resync: Box::new(on_resync), on_reopen: Box::new(|| {}) }
    }

    pub fn with_reopen(mut self, on_reopen: impl Fn() + Send + 'static) -> Self {
        self.on_reopen = Box::new(on_reopen);
        self
    }
}

/// A refusal that retrying cannot fix: the topic does not exist, or this client may not read it.
fn is_final(code: &str) -> bool {
    matches!(code, "not_found" | "permission_denied")
}

/// Follows one topic for as long as the connection lives: each message goes to the handler, and a stream
/// that ends is opened again from the topic's cursor, with a growing pause when the host keeps ending it.
/// `lost` is called when the connection itself is gone.
async fn follow<S: Source>(source: S, router: Router, topic: String, handler: Handler, lost: Arc<dyn Fn() + Send + Sync>) {
    let mut backoff = Backoff::default();
    let mut opened = false;
    loop {
        match source.open(&topic, router.cursor(&topic).as_ref()).await {
            Ok(mut events) => {
                if std::mem::replace(&mut opened, true) {
                    (handler.on_reopen)();
                }
                loop {
                    match events.next().await {
                        Ok(Some(message)) => {
                            let observed = router.observe(&topic, &message);
                            match (handler.on_message)(message) {
                                // Only a delivered snapshot or event shows the topic is healthy. A host that keeps
                                // answering `resync_required` never resets the backoff.
                                Flow::Continue if observed == Observed::Deliver => backoff.reset(),
                                Flow::Continue if observed == Observed::Other => {}
                                Flow::Continue => {
                                    (handler.on_resync)();
                                    break;
                                }
                                Flow::Resync => {
                                    router.dropped(&topic);
                                    (handler.on_resync)();
                                    break;
                                }
                                Flow::Stop => return,
                            }
                        }
                        Err(LinkError::Refused(err)) if is_final(&err.code) => return,
                        Ok(None) | Err(LinkError::Refused(_) | LinkError::Protocol(_)) => break,
                        Err(_) => {
                            lost();
                            return;
                        }
                    }
                }
            }
            Err(LinkError::Unavailable) => {
                lost();
                return;
            }
            Err(LinkError::Refused(err)) if is_final(&err.code) => return,
            // The cursor cannot be carried in a request: start again from a snapshot.
            Err(LinkError::RequestTooLarge(_)) => router.dropped(&topic),
            Err(_) => {}
        }
        tokio::time::sleep(backoff.next_delay()).await;
    }
}

/// The topics followed over one connection. Dropping it stops them, which cancels their streams on the
/// wire; the router keeps the cursors, so the next connection resumes.
pub struct Subscriptions<S: Source> {
    source: S,
    router: Router,
    lost: Arc<dyn Fn() + Send + Sync>,
    tasks: HashMap<String, JoinHandle<()>>,
}

impl<S: Source> Subscriptions<S> {
    pub fn new(source: S, router: Router, lost: impl Fn() + Send + Sync + 'static) -> Self {
        Self { source, router, lost: Arc::new(lost), tasks: HashMap::new() }
    }

    /// Starts following a topic; one already followed is restarted, from its cursor.
    pub fn add(&mut self, topic: &str, handler: Handler) {
        if let Some(old) = self.tasks.remove(topic) {
            old.abort();
        }
        let task = tokio::spawn(follow(self.source.clone(), self.router.clone(), topic.to_owned(), handler, self.lost.clone()));
        self.tasks.insert(topic.to_owned(), task);
    }

    /// Stops following a topic and forgets its cursor: what the owner shows for it is gone, so a later
    /// subscribe must start from a snapshot.
    pub fn remove(&mut self, topic: &str) {
        if let Some(task) = self.tasks.remove(topic) {
            task.abort();
        }
        self.router.forget(topic);
    }

    /// Forgets the cursor of a topic the owner is about to show from scratch.
    pub fn forget(&self, topic: &str) {
        self.router.forget(topic);
    }
}

impl<S: Source> Drop for Subscriptions<S> {
    fn drop(&mut self) {
        for task in self.tasks.values() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests;
