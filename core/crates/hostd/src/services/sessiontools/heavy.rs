//! `AcquireHeavySlot`: a slot of the host's heavy commands for a session, which `fugue exclusive`
//! asks for. It is held until the stream ends, and no longer than the run's token works.

use std::sync::Arc;

use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{BoxEventStream, CallContext, RpcResult};
use futures::FutureExt;

use super::rpc::{ended, SessionTools};
use crate::services::heavy::{HeavySlots, Lost};

impl SessionTools {
    /// For an attached session. The wait and the hold take none of the run's call places.
    pub(crate) async fn heavy_slot(
        &self,
        slots: &Arc<HeavySlots>,
        ctx: CallContext,
    ) -> RpcResult<BoxEventStream<pb::AcquireHeavySlotResponse>> {
        let binding = self.attached(ctx)?;
        let tokens = self.vendors.tokens();
        let (mut revoked, limits) = tokens.revocation(&binding).zip(tokens.limits(&binding)).ok_or_else(ended)?;
        let place = limits.heavy()?;
        let mut lost: Lost = async move {
            let _place = place;
            // Nothing is ever sent: it fails once the token is gone.
            let _ = revoked.changed().await;
            ended()
        }
        .boxed();
        let granted = slots.acquire(&mut lost).await?;
        // Asked again: the wait may have been long, and a locked vault refuses the call.
        self.attached(ctx)?;
        Ok(granted.stream(pb::AcquireHeavySlotResponse { acquired: true, ..Default::default() }, lost))
    }
}
