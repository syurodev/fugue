//! `FindWorkspaceFiles` for a file name a transcript shows (FUG-710). The path as written is looked at first; the
//! message and then the session are read only when the step before found nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_workspace::files::{NamedFile, NamedHits};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::time::Instant;

use super::errors::said;
use super::files::{Abandoned, QUERY_MAX_BYTES};
use super::work::Lane;
use super::WorkspaceHost;
use crate::errors::rpc_error;
use crate::services::transcript::{Scan, Transcripts};

/// How long each step may take once it runs: the wait for its turn is not counted.
const BUDGET: Duration = Duration::from_secs(3);

/// A session as a search starts from it.
pub(crate) struct Begun {
    pub(crate) workspace_id: String,
    /// Whether the vault is still unlocked, without a lock in between.
    pub(crate) still: Box<dyn Fn() -> bool + Send + Sync>,
}

/// What the search reads of the sessions.
pub(crate) trait NamedRecords: Send + Sync {
    /// `None` while the vault is locked.
    fn begin(&self, session: String) -> BoxFuture<'static, RpcResult<Option<Begun>>>;
    fn folders(&self, session: String, item: String) -> BoxFuture<'static, RpcResult<Vec<String>>>;
    /// The paths worked on that end with `name`, and how much `until` and the scan's reach let it see.
    fn touched(&self, session: String, name: String, until: Instant) -> BoxFuture<'static, RpcResult<(Vec<String>, Scan)>>;
}

impl NamedRecords for Arc<Transcripts> {
    fn begin(&self, session: String) -> BoxFuture<'static, RpcResult<Option<Begun>>> {
        let records = Arc::clone(self);
        async move {
            let begun = records.named_begin(&session).await.map_err(|error| rpc_error(&error))?;
            Ok(begun.map(|(workspace_id, epoch)| Begun { workspace_id, still: Box::new(move || records.named_still(&epoch)) }))
        }
        .boxed()
    }

    fn folders(&self, session: String, item: String) -> BoxFuture<'static, RpcResult<Vec<String>>> {
        let records = Arc::clone(self);
        async move { records.named_folders(&session, &item).await.map_err(|error| rpc_error(&error)) }.boxed()
    }

    fn touched(&self, session: String, name: String, until: Instant) -> BoxFuture<'static, RpcResult<(Vec<String>, Scan)>> {
        let records = Arc::clone(self);
        async move { records.named_touched(&session, &name, until).await.map_err(|error| rpc_error(&error)) }.boxed()
    }
}

fn locked() -> RpcError {
    said(Code::FailedPrecondition, "the vault is locked")
}

impl WorkspaceHost {
    /// Looks named files up in what `records` holds of the sessions.
    pub(crate) fn serve_named(&self, records: Arc<Transcripts>) {
        self.serve_named_from(Box::new(records));
    }

    pub(super) fn serve_named_from(&self, records: Box<dyn NamedRecords>) {
        // Set once, before the first request.
        drop(self.named.set(records));
    }

    pub(super) async fn find_named(
        self: Arc<Self>,
        workspace_id: String,
        name: String,
        asked: pb::NamedInSession,
    ) -> RpcResult<pb::FindWorkspaceFilesResponse> {
        if name.is_empty() || name.len() > QUERY_MAX_BYTES {
            return Err(said(Code::InvalidArgument, "a file name of at most 256 bytes is required"));
        }
        let Some(records) = self.named.get() else { return Err(said(Code::Unavailable, "the transcripts are not served")) };
        let Some(begun) = records.begin(asked.session_id.clone()).await? else { return Err(locked()) };
        // Only the workspace of the session is searched for what it says.
        if begun.workspace_id != workspace_id {
            return Err(said(Code::NotFound, "the session is not of this workspace"));
        }
        let abandoned = Abandoned(Arc::new(AtomicBool::new(false)));
        let (root, text) = (asked.root_name.clone(), name.clone());
        let written = self
            .with_workspace(workspace_id.clone(), Lane::Named, move |host, ws| Ok(host.model.named_as_written(ws, &root, &text)))
            .await?;
        let mut hits = NamedHits { files: written.into_iter().collect(), ..NamedHits::default() };
        // Older items left unread may hold the file: told when nothing is found.
        let mut older = false;
        if hits.files.is_empty() {
            let folders = records.folders(asked.session_id.clone(), asked.item_id).await?;
            let (root, text, named_folders) = (asked.root_name.clone(), name.clone(), folders.clone());
            let stop = Arc::clone(&abandoned.0);
            hits = self
                .with_workspace(workspace_id.clone(), Lane::Named, move |host, ws| {
                    let until = Instant::now() + BUDGET;
                    let named = NamedFile { root: &root, name: &text, folders: &named_folders };
                    Ok(host.model.named_in_folders(ws, &named, &|| Instant::now() >= until, &stop))
                })
                .await?;
            if hits.files.is_empty() {
                let (touched, scan) = records.touched(asked.session_id, name.clone(), Instant::now() + BUDGET).await?;
                older = scan == Scan::Older;
                let before = hits.unfinished || scan == Scan::Late;
                let stop = Arc::clone(&abandoned.0);
                hits = self
                    .with_workspace(workspace_id, Lane::Named, move |host, ws| {
                        let until = Instant::now() + BUDGET;
                        let named = NamedFile { root: &asked.root_name, name: &name, folders: &folders };
                        let expired = || Instant::now() >= until || stop.load(Ordering::Relaxed);
                        Ok(host.watch.named_elsewhere(&host.model, ws, &named, &touched, &expired, &stop))
                    })
                    .await?;
                hits.unfinished |= before;
            }
        }
        if !(begun.still)() {
            return Err(locked());
        }
        let found = !hits.files.is_empty();
        let files = hits.files.into_iter().map(|file| pb::FoundFile { root_name: file.root_name, path: file.path, ..Default::default() });
        Ok(pb::FindWorkspaceFilesResponse {
            files: files.collect(),
            truncated: hits.cut,
            unfinished: !found && (hits.unfinished || older),
            confirm: found && (hits.unsure || hits.unfinished),
            named: true,
            ..Default::default()
        })
    }
}
