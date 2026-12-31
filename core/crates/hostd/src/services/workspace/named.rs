//! `FindWorkspaceFiles` for a file name a transcript shows (FUG-710).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::RpcResult;
use fugue_workspace::files::NamedFile;
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::time::Instant;

use super::errors::said;
use super::files::Abandoned;
use super::work::Lane;
use super::WorkspaceHost;
use crate::errors::rpc_error;
use crate::services::transcript::{Names, Transcripts};

/// The longest name looked for.
const NAME_MAX_BYTES: usize = 512;
/// How long one search may take, the reading of the session included.
const BUDGET: Duration = Duration::from_secs(3);

/// Reads what a session says of a name: the session, the item and the name; `None` while the vault is locked.
pub(crate) type NamedSource = dyn Fn(String, String, String, Instant) -> BoxFuture<'static, RpcResult<Option<Names>>> + Send + Sync;

impl WorkspaceHost {
    /// Looks named files up in what `records` holds of the sessions.
    pub(crate) fn serve_named(&self, records: Arc<Transcripts>) {
        self.serve_named_from(Box::new(move |session, item, name, until| {
            let records = Arc::clone(&records);
            async move { records.names(&session, &item, &name, until).await.map_err(|error| rpc_error(&error)) }.boxed()
        }));
    }

    pub(super) fn serve_named_from(&self, source: Box<NamedSource>) {
        // Set once, before the first request.
        drop(self.named.set(source));
    }

    pub(super) async fn find_named(
        self: Arc<Self>,
        workspace_id: String,
        name: String,
        asked: pb::NamedInSession,
    ) -> RpcResult<pb::FindWorkspaceFilesResponse> {
        if name.is_empty() || name.len() > NAME_MAX_BYTES || name.contains('\0') {
            return Err(said(Code::InvalidArgument, "a file name of at most 512 bytes is required"));
        }
        let until = Instant::now() + BUDGET;
        let Some(source) = self.named.get() else { return Err(said(Code::Unavailable, "the transcripts are not served")) };
        let Some(names) = source(asked.session_id, asked.item_id, name.clone(), until).await? else {
            return Err(said(Code::FailedPrecondition, "the vault is locked"));
        };
        // Only the workspace of the session is searched for what it says.
        if names.workspace_id != workspace_id {
            return Err(said(Code::NotFound, "the session is not of this workspace"));
        }
        let abandoned = Abandoned(Arc::new(AtomicBool::new(false)));
        let stop = Arc::clone(&abandoned.0);
        let files = self
            .with_workspace(workspace_id, Lane::Search, move |host, ws| {
                let named = NamedFile { root: &asked.root_name, name: &name, folders: &names.folders, touched: &names.touched };
                let expired = || Instant::now() >= until || stop.load(Ordering::Relaxed);
                Ok(host.watch.find_named(&host.model, ws, &named, &expired, &stop))
            })
            .await?;
        let files = files.into_iter().map(|file| pb::FoundFile { root_name: file.root_name, path: file.path, ..Default::default() });
        Ok(pb::FindWorkspaceFilesResponse { files: files.collect(), ..Default::default() })
    }
}
