//! A message whose images are being scaled down. It has no turn and may have no run, so a Stop
//! finds it here: it then does not reach the vendor.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_vendor_contract::Input;
use tokio_util::sync::CancellationToken;

use super::deliver::stopped;
use super::failure::{public, Failed};
use super::sent::Sent;
use super::VendorSessions;
use crate::services::images;
use crate::services::sessiontools::VIEW_IMAGE;

/// The longest the images of one message are waited for, the wait for the decode place included.
const FIT_LIMIT: Duration = Duration::from_secs(60);
const TOO_SLOW: &str = "The images of this message could not be scaled down in time. Send fewer or smaller images.";

#[derive(Default)]
struct Waiting {
    next: u64,
    by_session: HashMap<String, Vec<(u64, CancellationToken)>>,
}

/// The messages being prepared, by session.
#[derive(Default)]
pub(super) struct Preparing(Arc<Mutex<Waiting>>);

fn lock(waiting: &Mutex<Waiting>) -> MutexGuard<'_, Waiting> {
    waiting.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Preparing {
    fn begin(&self, session: &str) -> Hold {
        let stop = CancellationToken::new();
        let mut waiting = lock(&self.0);
        waiting.next += 1;
        let id = waiting.next;
        waiting.by_session.entry(session.to_owned()).or_default().push((id, stop.clone()));
        Hold { waiting: Arc::clone(&self.0), session: session.to_owned(), id, stop }
    }

    /// Stops what is prepared for `session`; `false` when there is nothing.
    pub(super) fn stop(&self, session: &str) -> bool {
        let waiting = lock(&self.0);
        let of = waiting.by_session.get(session);
        of.into_iter().flatten().for_each(|(_, stop)| stop.cancel());
        of.is_some()
    }

    #[cfg(test)]
    pub(super) fn busy(&self, session: &str) -> bool {
        lock(&self.0).by_session.contains_key(session)
    }
}

/// One message being prepared, until this is dropped.
pub(super) struct Hold {
    waiting: Arc<Mutex<Waiting>>,
    session: String,
    id: u64,
    stop: CancellationToken,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut waiting = lock(&self.waiting);
        if let Some(of) = waiting.by_session.get_mut(&self.session) {
            of.retain(|(id, _)| *id != self.id);
            if of.is_empty() {
                waiting.by_session.remove(&self.session);
            }
        }
    }
}

/// `work`, unless a Stop or `limit` comes first. Blocking work it started ends by itself.
async fn bounded<T>(work: impl Future<Output = T>, stop: &CancellationToken, limit: Duration) -> Result<T, Failed> {
    tokio::select! {
        biased;
        () = stop.cancelled() => Err(stopped().untouched()),
        done = tokio::time::timeout(limit, work) => done.map_err(|_| Failed::too_large(TOO_SLOW.to_owned())),
    }
}

impl VendorSessions {
    /// Makes the files of `input` fit what goes to the vendor, or refuses the message: before
    /// anything is claimed or started, so a refused message leaves no turn and no row. The
    /// transcript keeps the originals.
    pub(super) async fn fit_input(&self, session: &str, input: &mut Input, sent: &mut Sent) -> Result<Option<Hold>, Failed> {
        let Some(limits) = self.image_limits() else { return Ok(None) };
        let small = input.attachments.is_empty() && input.text.len() < limits.line_bytes / 6;
        if small || images::all_as_they_are(&input.text, &input.attachments, limits) {
            return Ok(None);
        }
        let hold = self.preparing.begin(session);
        let tool = self.bridge.is_some().then_some(VIEW_IMAGE);
        let files = std::mem::take(&mut input.attachments);
        let work = images::fit_message(input.text.clone(), files, limits, tool);
        let fitted = bounded(work, &hold.stop, FIT_LIMIT).await?;
        input.attachments = fitted.map_err(|err| public(&err))?.map_err(Failed::too_large)?;
        sent.fitted(&input.attachments);
        sent.stop = Some(hold.stop.clone());
        Ok(Some(hold))
    }
}

#[cfg(test)]
mod tests {
    use fugue_platform::errcode::Code;

    use super::*;

    #[tokio::test]
    async fn the_work_is_bounded_in_time_and_ends_at_a_stop() {
        let stop = CancellationToken::new();
        let slow = bounded(std::future::pending::<()>(), &stop, Duration::ZERO).await.unwrap_err();
        assert_eq!((slow.code, slow.unsent), (Code::VendorAttachmentTooLarge, true));
        stop.cancel();
        let stopped = bounded(std::future::ready(()), &stop, Duration::ZERO).await.unwrap_err();
        assert_eq!((stopped.code, stopped.unsent), (Code::Canceled, true));
    }
}
