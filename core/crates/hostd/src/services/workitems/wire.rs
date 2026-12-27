//! The requests and answers of the service as the store's types: the port of
//! `workitems_proto.go`. Text of a tracker or of GitHub goes through `shown` on its way out, so
//! whoever converts an item names the masker.
//!
//! Callers: `rpc`, `create`, `link` and `roots`.

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_workitems as store;
use jiff::Timestamp;

use super::pr::{Ci, PullRequest, Reader};
use super::shown::shown;
use crate::errors::rpc_error;
use crate::services::transcript::{Masker, Plan};

pub(super) fn invalid(message: &str) -> RpcError {
    rpc_error(&Error::new(Code::InvalidArgument, message))
}

/// Sets a timestamp field. A time outside what a timestamp holds is left unset.
macro_rules! stamp {
    ($field:expr, $at:expr) => {
        if let Ok(at) = Timestamp::try_from($at) {
            let field = $field.get_or_insert_default();
            (field.seconds, field.nanos) = (at.as_second(), at.subsec_nanosecond());
        }
    };
}

/// An unset status filters nothing and picks the usual one.
pub(super) fn status(given: Option<pb::WorkItemStatusCategory>) -> RpcResult<Option<store::StatusCategory>> {
    use pb::WorkItemStatusCategory as Given;
    match given {
        Some(Given::WORK_ITEM_STATUS_CATEGORY_UNSPECIFIED) => Ok(None),
        Some(Given::WORK_ITEM_STATUS_CATEGORY_TODO) => Ok(Some(store::StatusCategory::Todo)),
        Some(Given::WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS) => Ok(Some(store::StatusCategory::InProgress)),
        Some(Given::WORK_ITEM_STATUS_CATEGORY_DONE) => Ok(Some(store::StatusCategory::Done)),
        None => Err(invalid("unknown status_category")),
    }
}

pub(super) fn required_status(given: Option<pb::WorkItemStatusCategory>) -> RpcResult<store::StatusCategory> {
    status(given)?.ok_or_else(|| invalid("status_category is required"))
}

pub(super) fn view(given: Option<pb::WorkItemListView>) -> RpcResult<store::ListView> {
    use pb::WorkItemListView as Given;
    match given {
        Some(Given::WORK_ITEM_LIST_VIEW_UNSPECIFIED | Given::WORK_ITEM_LIST_VIEW_ALL) => Ok(store::ListView::All),
        Some(Given::WORK_ITEM_LIST_VIEW_MINE) => Ok(store::ListView::Mine),
        None => Err(invalid("unknown list view")),
    }
}

pub(super) fn target_kind(given: Option<pb::WorkItemLinkTargetKind>) -> RpcResult<store::LinkTargetKind> {
    use pb::WorkItemLinkTargetKind as Given;
    match given {
        Some(Given::WORK_ITEM_LINK_TARGET_KIND_UNSPECIFIED) => Err(invalid("target_kind is required")),
        Some(Given::WORK_ITEM_LINK_TARGET_KIND_SESSION) => Ok(store::LinkTargetKind::Session),
        Some(Given::WORK_ITEM_LINK_TARGET_KIND_TEAM) => Ok(store::LinkTargetKind::Team),
        Some(Given::WORK_ITEM_LINK_TARGET_KIND_BRANCH) => Ok(store::LinkTargetKind::Branch),
        Some(Given::WORK_ITEM_LINK_TARGET_KIND_PR) => Ok(store::LinkTargetKind::Pr),
        None => Err(invalid("unknown target_kind")),
    }
}

pub(super) fn step_input(step: pb::WorkItemStepInput) -> store::StepInput {
    store::StepInput { step_id: step.step_id, done: step.done, content: step.content }
}

fn kind_word(kind: store::Kind) -> pb::WorkItemKind {
    match kind {
        store::Kind::Jira => pb::WorkItemKind::WORK_ITEM_KIND_JIRA,
        store::Kind::Local => pb::WorkItemKind::WORK_ITEM_KIND_LOCAL,
    }
}

fn status_word(status: store::StatusCategory) -> pb::WorkItemStatusCategory {
    use pb::WorkItemStatusCategory as Out;
    match status {
        store::StatusCategory::Todo => Out::WORK_ITEM_STATUS_CATEGORY_TODO,
        store::StatusCategory::InProgress => Out::WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS,
        store::StatusCategory::Done => Out::WORK_ITEM_STATUS_CATEGORY_DONE,
    }
}

fn snapshot(snapshot: &store::Snapshot, mask: &dyn Masker) -> pb::WorkItemSnapshot {
    use pb::WorkItemSnapshotSource as Source;
    let mut out = pb::WorkItemSnapshot {
        source: match snapshot.source {
            store::SnapshotSource::OAuth => Source::WORK_ITEM_SNAPSHOT_SOURCE_OAUTH,
            store::SnapshotSource::Transcript => Source::WORK_ITEM_SNAPSHOT_SOURCE_TRANSCRIPT,
        }
        .into(),
        status_name: shown(&snapshot.status_name, mask, false),
        status_category: status_word(snapshot.status_category).into(),
        title: shown(&snapshot.title, mask, false),
        assignee: shown(&snapshot.assignee, mask, false),
        ..Default::default()
    };
    let fields = snapshot.fields.iter().map(|(name, value)| (shown(name, mask, false), shown(value, mask, true)));
    out.fields.extend(fields);
    stamp!(out.fetched_at, snapshot.fetched_at);
    out
}

pub(super) fn link(link: &store::Link) -> pb::WorkItemLink {
    use pb::{WorkItemLinkSource as Source, WorkItemLinkState as State, WorkItemLinkTargetKind as Target};
    let mut out = pb::WorkItemLink {
        link_id: link.link_id.clone(),
        item_id: link.item_id.clone(),
        target_kind: match link.target_kind {
            store::LinkTargetKind::Session => Target::WORK_ITEM_LINK_TARGET_KIND_SESSION,
            store::LinkTargetKind::Team => Target::WORK_ITEM_LINK_TARGET_KIND_TEAM,
            store::LinkTargetKind::Branch => Target::WORK_ITEM_LINK_TARGET_KIND_BRANCH,
            store::LinkTargetKind::Pr => Target::WORK_ITEM_LINK_TARGET_KIND_PR,
        }
        .into(),
        target_ref: link.target_ref.clone(),
        source: match link.source {
            store::LinkSource::Prompt => Source::WORK_ITEM_LINK_SOURCE_PROMPT,
            store::LinkSource::McpRead => Source::WORK_ITEM_LINK_SOURCE_MCP_READ,
            store::LinkSource::Branch => Source::WORK_ITEM_LINK_SOURCE_BRANCH,
            store::LinkSource::Pr => Source::WORK_ITEM_LINK_SOURCE_PR,
            store::LinkSource::Mention => Source::WORK_ITEM_LINK_SOURCE_MENTION,
            store::LinkSource::Manual => Source::WORK_ITEM_LINK_SOURCE_MANUAL,
            store::LinkSource::TeamProposal => Source::WORK_ITEM_LINK_SOURCE_TEAM_PROPOSAL,
            store::LinkSource::TeamTask => Source::WORK_ITEM_LINK_SOURCE_TEAM_TASK,
        }
        .into(),
        state: match link.state {
            store::LinkState::Linked => State::WORK_ITEM_LINK_STATE_LINKED,
            store::LinkState::Suggested => State::WORK_ITEM_LINK_STATE_SUGGESTED,
            store::LinkState::Dismissed => State::WORK_ITEM_LINK_STATE_DISMISSED,
        }
        .into(),
        ..Default::default()
    };
    stamp!(out.first_at, link.first_at);
    stamp!(out.last_at, link.last_at);
    out
}

pub(super) fn note(note: &store::Note) -> pb::WorkItemNote {
    pb::WorkItemNote { revision: note.revision, markdown: note.markdown.clone(), ..Default::default() }
}

fn step(step: &store::Step) -> pb::WorkItemStep {
    let position = i32::try_from(step.position).unwrap_or(i32::MAX);
    pb::WorkItemStep { step_id: step.step_id.clone(), position, done: step.done, content: step.content.clone(), ..Default::default() }
}

/// The fields an item and its summary share.
macro_rules! head {
    ($message:ty, $item:expr, $mask:expr) => {{
        let item = $item;
        let mut out = <$message>::default();
        out.item_id = item.item_id.clone();
        out.kind = kind_word(item.kind).into();
        out.external_key = item.external_key.clone();
        out.external_site = item.external_site.clone();
        out.board_key = item.board_key.clone();
        out.key = item.key().to_owned();
        out.workspace_id = item.workspace_id.clone();
        out.status_category = status_word(item.status_category).into();
        out.revision = item.revision;
        out.vault_locked = item.vault_locked;
        out.title = item.title.clone();
        stamp!(out.created_at, item.created_at);
        stamp!(out.updated_at, item.updated_at);
        if let Some(at) = item.archived_at {
            stamp!(out.archived_at, at);
        }
        if let Some(kept) = &item.snapshot {
            *out.snapshot.get_or_insert_default() = snapshot(kept, $mask);
        }
        out
    }};
}

pub(super) fn item(item: &store::WorkItem, mask: &dyn Masker) -> pb::WorkItem {
    let mut out = head!(pb::WorkItem, item, mask);
    out.roots.clone_from(&item.roots);
    out.links = item.links.iter().map(link).collect();
    out.steps = item.steps.iter().map(step).collect();
    if let Some(kept) = &item.note {
        *out.note.get_or_insert_default() = note(kept);
    }
    out
}

pub(super) fn summary(item: &store::WorkItemSummary, mask: &dyn Masker) -> pb::WorkItemSummary {
    head!(pb::WorkItemSummary, item, mask)
}

/// A message with content the vault seals or the mask covers.
pub(super) trait Sealed {
    /// Leaves it as a read of a locked vault would: no title, step, note, snapshot or plan,
    /// and no title of a pull request.
    fn seal_off(&mut self);
}

impl Sealed for pb::WorkItem {
    fn seal_off(&mut self) {
        self.vault_locked = true;
        self.title.clear();
        self.snapshot = Default::default();
        self.steps.clear();
        self.note = Default::default();
        self.session_plans.clear();
        self.pull_requests.iter_mut().for_each(|pr| pr.title.clear());
    }
}

impl Sealed for pb::WorkItemSummary {
    fn seal_off(&mut self) {
        self.vault_locked = true;
        self.title.clear();
        self.snapshot = Default::default();
        self.pull_requests.iter_mut().for_each(|pr| pr.title.clear());
    }
}

impl Sealed for pb::WorkItemNote {
    fn seal_off(&mut self) {
        self.markdown.clear();
    }
}

impl<T: Sealed> Sealed for Vec<T> {
    fn seal_off(&mut self) {
        self.iter_mut().for_each(Sealed::seal_off);
    }
}

pub(super) fn reader(reader: Reader) -> pb::WorkItemPRReaderState {
    use pb::WorkItemPRReaderState as Out;
    match reader {
        Reader::Ok => Out::WORK_ITEM_PR_READER_STATE_OK,
        Reader::GhMissing => Out::WORK_ITEM_PR_READER_STATE_GH_MISSING,
        Reader::GhLoggedOut => Out::WORK_ITEM_PR_READER_STATE_GH_LOGGED_OUT,
    }
}

/// One request as a client is shown it; `None` when its repository or address holds a protected
/// value, which masking would turn into another address.
pub(super) fn pull_request(pr: &PullRequest, mask: &dyn Masker) -> Option<pb::WorkItemPullRequest> {
    use pb::WorkItemCombinedCI as Checks;
    if mask.redact(&pr.url) != pr.url.as_str() || mask.redact(&pr.repo) != pr.repo.as_str() {
        return None;
    }
    let mut out = pb::WorkItemPullRequest {
        repo: pr.repo.clone(),
        number: pr.number,
        url: pr.url.clone(),
        title: shown(&pr.title, mask, false),
        state: pr.state.clone(),
        draft: pr.draft,
        review_decision: pr.review.clone(),
        combined_ci: match pr.ci {
            Ci::None => Checks::WORK_ITEM_COMBINED_CI_NONE,
            Ci::Success => Checks::WORK_ITEM_COMBINED_CI_SUCCESS,
            Ci::Pending => Checks::WORK_ITEM_COMBINED_CI_PENDING,
            Ci::Failure => Checks::WORK_ITEM_COMBINED_CI_FAILURE,
        }
        .into(),
        ..Default::default()
    };
    if let Some(at) = pr.updated_at {
        stamp!(out.updated_at, at);
    }
    Some(out)
}

fn plan_status(step: i64, current: i64) -> &'static str {
    match step.cmp(&current) {
        _ if current <= 0 => "pending",
        std::cmp::Ordering::Less => "done",
        std::cmp::Ordering::Equal => "in_progress",
        std::cmp::Ordering::Greater => "pending",
    }
}

pub(super) fn plan(session: &str, plan: Plan) -> pb::SessionPlan {
    let steps = plan.steps.into_iter().zip(1_i64..).map(|(text, number)| pb::SessionPlanStep {
        text,
        status: plan_status(number, plan.current_step).to_owned(),
        ..Default::default()
    });
    let mut out = pb::SessionPlan { session_id: session.to_owned(), item_id: plan.item_id, steps: steps.collect(), ..Default::default() };
    // Only the form the store writes; anything else is no time.
    if let Ok(at) = plan.changed_at.parse::<Timestamp>() {
        let field = out.updated_at.get_or_insert_default();
        (field.seconds, field.nanos) = (at.as_second(), at.subsec_nanosecond());
    }
    out
}
