//! What is answered from the turn baselines: the changed-line marks of `ReadLocalFile`, and
//! `ReadTurnBaseline`.
//!
//! A baseline holds text that may be gone from the disk, so it is given only to the workspace of
//! its session and only while the vault is unlocked.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::RpcResult;
use fugue_snapshot::{BaselineStatus, BaselineView};
use fugue_workspace::files::{LocalContent, LocalFile};
use futures::future::BoxFuture;

use super::errors::said;
use super::files::wire;
use super::line_diff::differences;
use super::work::Lane;
use super::{Caller, WorkspaceHost};

/// How long one comparison may take.
pub(super) const BUDGET: Duration = Duration::from_millis(500);
/// Parts the file's own stamp from the name of the baseline in the stamp of an answer.
const STAMP_MARK: &str = "#marks:";

/// Whether the vault is still in the unlock it was asked in.
pub(crate) type Still = Box<dyn Fn() -> bool + Send>;
/// The workspace of a session, when it can be read.
type WorkspaceOf = dyn Fn(String) -> BoxFuture<'static, Option<String>> + Send + Sync;
type Unlocked = dyn Fn() -> Option<Still> + Send + Sync;
type Holders = dyn Fn(&Path) -> Vec<String> + Send + Sync;

/// What the marks are read from, beside the baselines themselves.
pub(crate) struct MarkSource {
    /// The sessions that keep a baseline of a file, the latest-started turn first.
    pub(crate) holders: Box<Holders>,
    /// The workspace of a session; `None` when the session is not known.
    pub(crate) workspace_of: Box<WorkspaceOf>,
    /// `None` while the vault is not unlocked.
    pub(crate) unlocked: Box<Unlocked>,
}

/// What a read with marks is compared with.
pub(super) enum Basis {
    Locked,
    None,
    Kept { still: Still, session: String, view: BaselineView, path: PathBuf },
}

impl Basis {
    fn name(&self, full_old_line: i64) -> String {
        match self {
            Self::Locked => format!("{STAMP_MARK}locked"),
            Self::None => format!("{STAMP_MARK}none"),
            Self::Kept { session, view, .. } => format!("{STAMP_MARK}{session}:{}:{full_old_line}", view.turn_id),
        }
    }

    /// The file's part of a known stamp, if it was answered with this very baseline.
    pub(super) fn known<'a>(&self, stamp: &'a str, full_old_line: i64) -> Option<&'a str> {
        stamp.strip_suffix(self.name(full_old_line).as_str()).filter(|file| !file.is_empty())
    }

    /// The marks of what was read and the stamp of the answer. Made on the thread that read, as
    /// the comparison takes time.
    pub(super) fn marks(self, file: &LocalFile, full_old_line: i64, budget: Duration) -> (Option<pb::LineMarks>, String) {
        let stamped = |basis: &Self| match file.stamp.is_empty() {
            true => String::new(),
            false => format!("{}{}", file.stamp, basis.name(full_old_line)),
        };
        let LocalContent::Text { content, truncated: false, .. } = &file.content else { return (None, stamped(&self)) };
        let status = |status: &str| pb::LineMarks { status: status.to_owned(), ..Default::default() };
        let Self::Kept { still, session, view, path } = &self else {
            let word = if matches!(self, Self::Locked) { "locked" } else { "none" };
            return (Some(status(word)), stamped(&self));
        };
        // Another file than the one the baseline was asked for: a link changed in between.
        if Path::new(&file.resolved_path) != path {
            return (Some(status("none")), stamped(&Self::None));
        }
        let compared = match view.status {
            BaselineStatus::Available => differences(&view.content, content, full_old_line, budget),
            _ => None,
        };
        if !still() {
            return (Some(status("locked")), stamped(&Self::Locked));
        }
        let mut out = status("too_large");
        out.session_id.clone_from(session);
        out.turn_id.clone_from(&view.turn_id);
        out.file_existed = view.file_existed;
        if let Some(found) = compared {
            out.status = "ready".to_owned();
            out.added_lines = wire(found.added);
            out.removed_lines = wire(found.removed);
            out.changes = found.changes;
        }
        (Some(out), stamped(&self))
    }
}

impl WorkspaceHost {
    /// The baseline a read of `path` is compared with: that of `session`, or with none named that
    /// of the latest turn, in both cases only of a session of the workspace.
    pub(super) async fn marks_basis(self: &Arc<Self>, id: &str, root: &str, path: &str, session: &str) -> RpcResult<Basis> {
        let (Some(source), Some(baselines)) = (self.marks.get(), self.baselines.get()) else { return Ok(Basis::None) };
        let Some(still) = (source.unlocked)() else { return Ok(Basis::Locked) };
        let (root, path) = (root.to_owned(), path.to_owned());
        // A look, not a read. What it refuses the read refuses too, and says so.
        let found =
            self.with_workspace(id.to_owned(), Lane::Files, move |host, ws| Ok(host.model.look_local_file(ws, &root, &path).ok())).await?;
        // Outside the roots of the workspace there is nothing to mark.
        let Some(found) = found.filter(|found| !found.root_name.is_empty()) else { return Ok(Basis::None) };
        let path = PathBuf::from(found.resolved_path);
        let sessions = match session.is_empty() {
            true => (source.holders)(&path),
            false => vec![session.to_owned()],
        };
        for session in sessions {
            if (source.workspace_of)(session.clone()).await.as_deref() != Some(id) {
                continue;
            }
            let view = baselines(&session, &path);
            if view.status == BaselineStatus::None {
                continue;
            }
            return Ok(Basis::Kept { still, session, view, path });
        }
        Ok(Basis::None)
    }

    /// What a file held when the turn of this session that last changed it started, from the copy
    /// the turn snapshots keep in memory. It is looked up by name, so that a file that is gone is
    /// not refused: one a turn was seen to delete answers `none`. The path is confined to the root
    /// like that of a read. As for the marks, only a session of the workspace is answered, and no
    /// text while the vault is locked.
    pub(super) async fn turn_baseline(
        self: Arc<Self>,
        _: Caller,
        req: pb::ReadTurnBaselineRequest,
    ) -> RpcResult<pb::ReadTurnBaselineResponse> {
        if req.session_id.is_empty() {
            return Err(said(Code::InvalidArgument, "session_id is required"));
        }
        let (id, root, path) = (req.workspace_id.clone(), req.root_name, req.path);
        let path =
            self.with_workspace(req.workspace_id, Lane::Files, move |host, ws| host.model.resolve_path_or_gone(ws, &root, &path)).await?;
        let status = |status: &str| pb::ReadTurnBaselineResponse { status: status.to_owned(), ..Default::default() };
        let (Some(source), Some(baselines)) = (self.marks.get(), self.baselines.get()) else { return Ok(status("none")) };
        let Some(still) = (source.unlocked)() else { return Ok(status("locked")) };
        if (source.workspace_of)(req.session_id.clone()).await.as_deref() != Some(id.as_str()) {
            return Ok(status("none"));
        }
        let view = baselines(&req.session_id, &path);
        if !still() {
            return Ok(status("locked"));
        }
        Ok(pb::ReadTurnBaselineResponse {
            status: view.status.as_str().to_owned(),
            turn_id: view.turn_id,
            content: view.content,
            file_existed: view.file_existed,
            ..Default::default()
        })
    }
}
