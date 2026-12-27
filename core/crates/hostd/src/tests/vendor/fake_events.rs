//! The observations of a fake session.

use std::sync::atomic::Ordering;
use std::sync::Arc;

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
            let observation = self.receiver.recv().await?;
            self.partial = observation.partial.as_ref().map(|partial| Arc::clone(&partial.text));
            Some(observation)
        }
        .boxed()
    }
}
