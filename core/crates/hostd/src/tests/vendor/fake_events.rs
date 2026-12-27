//! The observations of a fake session.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use fugue_transcript::Item;
use fugue_vendor_contract::{Events, Observation};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::mpsc;

use super::fake::Vendor;

pub(super) struct FakeEvents {
    pub(super) receiver: mpsc::UnboundedReceiver<Observation>,
    pub(super) vendor: Arc<Vendor>,
    /// The live text handed out last: the host must have let go of it before asking again.
    pub(super) partial: Option<Arc<String>>,
}

/// What reading does besides handing out what was emitted.
#[derive(Default)]
pub(super) struct Script {
    /// So many copies of this item are handed out at once, through nothing of tokio's, so that no budget of its tasks
    /// cuts a group of them.
    pub(super) flood: Option<(usize, Item)>,
    /// Sees each emitted observation as it is read, before it is handed out.
    pub(super) on_read: Option<OnRead>,
}

pub(super) type OnRead = Box<dyn FnMut(&Observation) + Send>;

impl Script {
    fn flooded(&mut self) -> Option<Observation> {
        let (left, item) = self.flood.as_mut()?;
        *left = left.checked_sub(1)?;
        let mut item = item.clone();
        item.id = format!("flood-{left}");
        Some(Observation { records: vec![item], ..Default::default() })
    }
}

impl Vendor {
    pub(super) fn emit(&self, observation: Observation) {
        self.output.lock().unwrap().as_ref().unwrap().send(observation).unwrap();
    }

    /// The vendor process ends by itself.
    pub(super) fn crash(&self) {
        self.output.lock().unwrap().take();
    }
}

impl Drop for FakeEvents {
    fn drop(&mut self) {
        self.vendor.events_dropped.store(true, Ordering::SeqCst);
    }
}

impl Events for FakeEvents {
    fn next(&mut self) -> BoxFuture<'_, Option<Observation>> {
        async move {
            if let Some(partial) = self.partial.take() {
                assert_eq!(Arc::strong_count(&partial), 1, "the live text is still held by the host");
            }
            if let Some(flooded) = self.vendor.script.lock().unwrap().flooded() {
                return Some(flooded);
            }
            let observation = self.receiver.recv().await?;
            if let Some(on_read) = self.vendor.script.lock().unwrap().on_read.as_mut() {
                on_read(&observation);
            }
            self.partial = observation.partial.as_ref().map(|partial| Arc::clone(&partial.text));
            Some(observation)
        }
        .boxed()
    }
}
