//! What the sessions say, taken from the transcript as it is committed: the port of the queue of
//! `workitems_observer.go`. The rules are in `link_rules`.
//!
//! [`Observer::committed`] runs on the path that stores a session's events, so it only copies the
//! texts it needs and puts them in a queue that is bounded in items and in bytes; what does not
//! fit is dropped. Nothing is taken while the vault is locked. One task works the queue, and
//! [`Observer::close`] lets it finish what waits, within a deadline.
//!
//! Callers: the transcript service (through `Committed`) and `mod`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_workitems::MAX_SNAPSHOT_INPUT_BYTES;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::link_rules::{Linker, Said, SCANNED_BYTES};
use crate::config::LogLevel;
use crate::services::transcript::Committed;

/// Room for many groups of a busy session, which hands over up to thirty-two items at once (FUG-668).
const QUEUED: usize = 2048;
/// The most bytes of text that wait.
const QUEUED_BYTES: usize = 8 * 1024 * 1024;
/// The most bytes of a tool's input that are read for its key.
const INPUT_BYTES: usize = 64 * 1024;

struct Observation {
    session: String,
    said: Said,
    bytes: usize,
}

pub(super) struct Observer {
    linker: Arc<Linker>,
    queue: Mutex<Option<mpsc::Sender<Observation>>>,
    waiting: Arc<AtomicUsize>,
    worker: Mutex<Option<JoinHandle<()>>>,
    #[cfg(test)]
    taken: AtomicUsize,
    #[cfg(test)]
    done: Arc<AtomicUsize>,
}

/// Whether `text` could hold a key: a dash before a digit that is not zero.
fn may_name_a_key(text: &str) -> bool {
    text.as_bytes().windows(2).any(|pair| pair[0] == b'-' && matches!(pair[1], b'1'..=b'9'))
}

fn cut(text: &str, limit: usize) -> String {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// What the rules read of `item`; `None` when they would do nothing with it.
fn said(item: &Item) -> Option<Said> {
    match (item.kind, &item.content, &item.metadata) {
        (Kind::UserMessage, content, _) => {
            // The branch is read after a prompt whatever it says.
            let text = match content {
                Some(Content::UserMessage(message)) => cut(&message.text, SCANNED_BYTES),
                _ => String::new(),
            };
            Some(Said::Prompt(text))
        }
        (Kind::AssistantMessage, Some(Content::AssistantMessage(message)), _) => {
            may_name_a_key(&message.text).then(|| Said::Mention(cut(&message.text, SCANNED_BYTES)))
        }
        (Kind::Command, Some(Content::Command(command)), _) => {
            let text = format!("{} {}", command.name, command.args.join(" "));
            may_name_a_key(&text).then(|| Said::Mention(cut(&text, SCANNED_BYTES)))
        }
        (Kind::ToolCall, Some(Content::ToolCall(call)), Some(Metadata::ToolCall(meta))) => {
            let named = may_name_a_key(&call.input) || may_name_a_key(&call.output);
            named.then(|| Said::Tool {
                name: meta.tool_name.clone(),
                input: if call.input.len() <= INPUT_BYTES { call.input.clone() } else { String::new() },
                // Past what the parser reads it is only searched for mentions.
                output: cut(&call.output, if call.output.len() <= MAX_SNAPSHOT_INPUT_BYTES { call.output.len() } else { SCANNED_BYTES }),
                succeeded: meta.status == "succeeded",
                at: item.updated_at.or(item.created_at),
            })
        }
        _ => None,
    }
}

fn size(said: &Said) -> usize {
    match said {
        Said::Prompt(text) | Said::Mention(text) => text.len(),
        Said::Tool { name, input, output, .. } => name.len() + input.len() + output.len(),
    }
}

impl Observer {
    pub(super) fn start(linker: Arc<Linker>) -> Self {
        let (queue, mut observations) = mpsc::channel::<Observation>(QUEUED);
        let waiting = Arc::new(AtomicUsize::new(0));
        #[cfg(test)]
        let done = Arc::new(AtomicUsize::new(0));
        #[cfg(test)]
        let counted = Arc::clone(&done);
        let (working, held) = (Arc::clone(&linker), Arc::clone(&waiting));
        let worker = tokio::spawn(async move {
            while let Some(next) = observations.recv().await {
                working.session(&next.session, next.said).await;
                held.fetch_sub(next.bytes, Ordering::AcqRel);
                #[cfg(test)]
                counted.fetch_add(1, Ordering::AcqRel);
            }
        });
        Self {
            linker,
            queue: Mutex::new(Some(queue)),
            waiting,
            worker: Mutex::new(Some(worker)),
            #[cfg(test)]
            taken: AtomicUsize::new(0),
            #[cfg(test)]
            done,
        }
    }

    /// Takes no more and finishes what waits, for at most `deadline`.
    pub(super) async fn close(&self, deadline: Duration) {
        drop(self.queue.lock().unwrap_or_else(PoisonError::into_inner).take());
        let worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut worker) = worker {
            if tokio::time::timeout(deadline, &mut worker).await.is_err() {
                worker.abort();
                self.linker.logger.log(LogLevel::Warn, "work items: the observer did not finish in time");
            }
        }
    }

    /// Whether all that was taken has been worked.
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.done.load(Ordering::Acquire) == self.taken.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn taken(&self) -> usize {
        self.taken.load(Ordering::Acquire)
    }
}

impl Committed for Observer {
    fn committed(&self, session: &str, item: &Item) {
        if session.is_empty() || !self.linker.unlocked() {
            return;
        }
        let Some(said) = said(item) else { return };
        let Some(queue) = self.queue.lock().unwrap_or_else(PoisonError::into_inner).clone() else { return };
        let bytes = size(&said);
        let fits = self.waiting.fetch_add(bytes, Ordering::AcqRel) + bytes <= QUEUED_BYTES;
        if fits && queue.try_send(Observation { session: session.to_owned(), said, bytes }).is_ok() {
            #[cfg(test)]
            self.taken.fetch_add(1, Ordering::AcqRel);
            return;
        }
        self.waiting.fetch_sub(bytes, Ordering::AcqRel);
        self.linker.logger.log(LogLevel::Warn, "work items: the observer's queue is full; an item is not looked at");
    }
}
