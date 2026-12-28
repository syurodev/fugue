//! `ListSessionTree`: one workspace's sidebar, with every status, title and status line decided
//! here. The port of `session_tree.go`, `session_tree_rows.go` and `session_tree_build.go`, but
//! the order and the grouping differ (FUG-685, FUG-690, `docs/ports.md`): the sessions stand
//! directly under the workspace, newest created first, closed ones among them, and the older idle
//! ones behind "Show more". No team is run here, so there are no leads and members.

mod build;
mod order;
mod reread;
mod rows;

pub(super) use reread::Rereads;
pub(crate) use rows::pull_state_wire;

use std::collections::HashMap;
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_rpc::{RpcResult, RpcRouter};

use super::failure::{public, Failed};
use super::rpc::{answered, logged, REQUEST_MAX_BYTES, SERVICE};
use super::VendorSessions;
use crate::services::Core;

/// The ids a client pins, the filter it types and the floor it sends back.
const MAX_IDS: usize = 256;
const MAX_QUERY_BYTES: usize = 256;
const MAX_FLOOR_BYTES: usize = 256;

/// The requests that wait for the user, as the tree counts them.
pub(crate) trait PendingRequests: Send + Sync {
    /// The session of each open request and the sequence of the `interaction` topic, of one
    /// moment.
    fn pending(&self) -> (Vec<String>, u64);
}

impl VendorSessions {
    pub(in crate::services::vendor) async fn session_tree(
        self: &Arc<Self>,
        requests: &dyn PendingRequests,
        request: pb::ListSessionTreeRequest,
    ) -> Result<pb::ListSessionTreeResponse, Failed> {
        let ids = request.pinned_session_ids.len().max(request.seen_session_ids.len());
        if ids > MAX_IDS || request.query.len() > MAX_QUERY_BYTES || request.shown_floor.len() > MAX_FLOOR_BYTES {
            return Err(Failed::new(Code::InvalidArgument, "the session tree request is over its limits"));
        }
        if request.workspace_id.is_empty() {
            return Err(Failed::new(Code::InvalidArgument, "workspace_id is required"));
        }
        // The sequence is that of this read, before anything the rows add to it.
        let (records, sequence) = self.transcripts.records().session_list().await.map_err(|err| public(&err))?;
        let records = records.into_iter().filter(|record| record.workspace_id == request.workspace_id).collect();
        let views = self.listed_all(records).await;
        let (waiting, interaction_sequence) = requests.pending();
        let mut counts: HashMap<String, u32> = HashMap::new();
        for session in waiting {
            *counts.entry(session).or_default() += 1;
        }
        // One query for all rows: what `gh` last said, with no text of a request.
        let pulls = self.transcripts.records().pull_summaries().await.map_err(|err| public(&err))?;
        let mut rows = rows::rows(views, &counts, self.transcripts.now());
        rows.iter_mut().for_each(|row| rows::with_pulls(row, pulls.get(&row.wire.session_id)));
        let tree = build::tree(rows, &request, self.transcripts.now());
        let blocked = self.start_blocked(&request.workspace_id);
        if let Some(said) = blocked {
            self.read_again(request.workspace_id.clone(), said);
        }
        Ok(pb::ListSessionTreeResponse {
            open: tree.open,
            rows_above: tree.rows_above,
            remaining: tree.remaining,
            shown_floor: tree.shown_floor,
            start_session_id: tree.start.0,
            start_at_work: tree.start.1,
            new_session_blocked: blocked.unwrap_or_default().to_owned(),
            sequence: u64::try_from(sequence).unwrap_or_default(),
            interaction_sequence,
            ..Default::default()
        })
    }
}

pub(super) fn routes(
    router: RpcRouter,
    core: &Arc<Core>,
    service: &Arc<VendorSessions>,
    requests: Arc<dyn PendingRequests>,
) -> RpcResult<RpcRouter> {
    let (state, shared) = (Arc::clone(&core.state), Arc::clone(service));
    router
        .route_unary(SERVICE, "ListSessionTree", move |ctx, req: pb::ListSessionTreeRequest| {
            let (state, service, requests) = (Arc::clone(&state), Arc::clone(&shared), Arc::clone(&requests));
            async move {
                let ids = logged("workspace_id", &req.workspace_id);
                let caller = Arc::clone(&service);
                let work = async move { service.session_tree(requests.as_ref(), req).await };
                answered(state, caller, ctx, "session_tree", ids, work).await
            }
        })
        .with_message_limit(SERVICE, "ListSessionTree", REQUEST_MAX_BYTES)
}
