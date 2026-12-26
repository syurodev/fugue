//! `TranscriptRows`: the stored window with what is streaming, projected into rows. The port of
//! `internal/app/transcript_rows.go`, `transcript_rows_live.go` and `transcript_rows_resume.go`.

use std::collections::{HashMap, HashSet};

use fugue_platform::errcode::Error;
use fugue_proto::generated::fugue::transcript::v1::{
    TranscriptRowItem, TranscriptRowRecord, TranscriptRowsRequest, TranscriptRowsResponse,
};
use fugue_transcript::{parse_row_time, project, Kind, ProjectOptions, Projection, RowItem};
use fugue_urlpolicy::Kind as ImageKind;
use fugue_vendorstore::{refusal_of, Refusal, Session, StoredItem};

use super::read::{values_changing, MASK_ATTEMPTS};
use super::window::{Cursor, Window};
use super::wire_rows::{self, Out};
use super::{locked_meanwhile, not_negative, session_error, Transcripts};

const RESUMED_CAP: usize = 32;

/// A session in this state has no live process, so nothing of it still works. What its last process
/// left running stays so in the store until the stop of that process is proved; what is read says
/// that its end is unknown.
pub(super) fn has_no_process(state: &str) -> bool {
    matches!(state, "detached" | "closed")
}

pub(super) fn show_cut_off(state: &str, items: &mut [RowItem]) {
    if !has_no_process(state) {
        return;
    }
    for item in items.iter_mut().filter(|item| item.is_running()) {
        "unknown".clone_into(&mut item.meta.status);
        item.streaming = false;
    }
}

/// The commands of a vendor that start several model runs.
fn multi_agent_commands(vendor: &str) -> Vec<String> {
    let commands: &[&str] = if vendor == "agy" { &["swarm", "teamwork", "run-workflow"] } else { &[] };
    commands.iter().map(|&c| c.to_owned()).collect()
}

/// The stored subagent runs that a tool call of `items` brought back and that `items` do not hold.
fn resumed_ids(items: &[RowItem]) -> Vec<String> {
    let mut seen: HashSet<&str> = items.iter().map(|item| item.id.as_str()).collect();
    let resumes = |item: &&RowItem| item.kind == Kind::ToolCall && !item.meta.resumes.is_empty();
    let named = items.iter().rev().filter(resumes).map(|item| item.meta.resumes.as_str());
    named.filter(|id| seen.insert(id)).take(RESUMED_CAP).map(str::to_owned).collect()
}

fn distinct_tasks(lists: [&[RowItem]; 2]) -> Vec<String> {
    let mut seen = HashSet::new();
    let tasks = lists.into_iter().flatten().map(|item| item.meta.task_id.as_str());
    tasks.filter(|id| !id.is_empty() && seen.insert(*id)).map(str::to_owned).collect()
}

impl Transcripts {
    /// The stored items as the projection reads them, with what streams over them. Locked items
    /// carry no view and nothing is decrypted.
    pub(super) async fn row_items(&self, session: &str, stored: &[StoredItem], locked: bool) -> Result<Vec<RowItem>, Error> {
        let mut generation = self.mask.generation();
        for _ in 0..MASK_ATTEMPTS {
            let items = self.row_items_once(session, stored, locked).await?;
            if locked || self.masked_alike(&mut generation) {
                return Ok(items);
            }
        }
        Err(values_changing())
    }

    async fn row_items_once(&self, session: &str, stored: &[StoredItem], locked: bool) -> Result<Vec<RowItem>, Error> {
        let live =
            if locked { HashMap::new() } else { self.live_of(session).map(|live| live.views(self.mask.generation())).unwrap_or_default() };
        let mut items = Vec::with_capacity(stored.len());
        for stored in stored {
            let view = if locked { None } else { Some(self.cached_view(session, stored).await?) };
            let mut item = wire_rows::row_item(stored, view, locked)?;
            if let Some(current) = live.get(&stored.id).filter(|current| current.revision >= item.revision) {
                item.streaming = true;
                item.view.text.clone_from(&current.view.text);
                item.view.truncated = current.view.truncated;
                item.view.omitted_bytes = i64::try_from(current.view.omitted_bytes).unwrap_or(i64::MAX);
            }
            items.push(item);
        }
        Ok(items)
    }

    /// The streaming items that are not stored yet, oldest first.
    async fn live_items(&self, session: &str, window: &[RowItem]) -> Result<Vec<RowItem>, Error> {
        let Some(live) = self.live_of(session) else { return Ok(Vec::new()) };
        let held: HashSet<&str> = window.iter().map(|item| item.id.as_str()).collect();
        let mut views: Vec<_> = live
            .views(self.mask.generation())
            .into_iter()
            .filter(|(id, v)| !held.contains(id.as_str()) && v.kind != Kind::Unknown)
            .collect();
        views.sort_by_key(|(_, live)| live.arrival);
        // What streams is of the turn that started last, which need not be that of the last item: a
        // subagent's late decision stands in an older one.
        let mut seen = HashSet::new();
        let turn = window.iter().fold("live", |newest, item| if seen.insert(&item.turn_id) { &item.turn_id } else { newest });
        let arrived = |at| parse_row_time(&fugue_platform::clock::rfc3339_utc(at));
        let mut out = Vec::new();
        for (id, live) in views {
            match self.store.stored_item(session, &id).await {
                Ok(_) => continue,
                Err(err) if refusal_of(&err) == Some(Refusal::ItemNotFound) => {}
                Err(err) => return Err(err),
            }
            let mut item = RowItem {
                id,
                turn_id: turn.to_owned(),
                kind: live.kind,
                revision: live.revision,
                streaming: true,
                created_at: arrived(live.arrived_at),
                updated_at: arrived(live.arrived_at),
                ..RowItem::default()
            };
            item.view.text = live.view.text;
            item.view.files = live.view.files;
            item.view.truncated = live.view.truncated;
            item.view.omitted_bytes = i64::try_from(live.view.omitted_bytes).unwrap_or(i64::MAX);
            out.push(item);
        }
        Ok(out)
    }

    /// The subagent items each task of the window or the cut turn belongs to.
    async fn known_parents(&self, session: &str, window: &[RowItem], older: &[RowItem]) -> Result<HashMap<String, String>, Error> {
        let tasks = distinct_tasks([window, older]);
        let mut parents = HashMap::new();
        if tasks.is_empty() {
            return Ok(parents);
        }
        let named: HashSet<String> = tasks.iter().cloned().collect();
        for item in self.store.parent_candidates(session, tasks).await? {
            if named.contains(&item.id) {
                parents.insert(item.id.clone(), item.id.clone());
            }
            let task = &item.metadata.task_id;
            if Kind::parse(&item.kind) == Kind::Subagent && named.contains(task) {
                parents.entry(task.clone()).or_insert_with(|| item.id.clone());
            }
        }
        Ok(parents)
    }

    /// The items and options of one projection, read either open or locked.
    async fn input(&self, row: &Session, window: &Window, locked: bool) -> Result<(Vec<RowItem>, ProjectOptions), Error> {
        let session = row.id.as_str();
        let mut items = self.row_items(session, &window.items, locked).await?;
        let mut options = ProjectOptions { partial_turn: window.partial, open_tail_turn: window.open_tail, ..ProjectOptions::default() };
        if window.partial {
            let older = |item: &StoredItem| {
                let mut row = wire_rows::row_item(item, None, false)?;
                (row.created_at, row.updated_at) = (None, None);
                Ok::<_, Error>(row)
            };
            options.older = window.older.iter().map(older).collect::<Result<_, _>>()?;
        }
        options.known_parents = self.known_parents(session, &items, &options.older).await?;
        if window.at_tail && !locked {
            let live = self.live_items(session, &items).await?;
            items.extend(live);
        }
        let mut runs = Vec::new();
        for id in resumed_ids(&items) {
            match self.store.stored_item(session, &id).await {
                Ok(item) if Kind::parse(&item.kind) == Kind::Subagent => runs.push(item),
                Ok(_) => {}
                Err(err) if refusal_of(&err) == Some(Refusal::ItemNotFound) => {}
                Err(err) => return Err(err),
            }
        }
        let mut resumed = self.row_items(session, &runs, locked).await?;
        show_cut_off(&row.state, &mut items);
        show_cut_off(&row.state, &mut resumed);
        options.resumed = resumed.into_iter().map(|item| (item.id.clone(), item)).collect();
        Ok((items, options))
    }

    /// Remembers the remote images a response shows, so their reads need no scan.
    pub(super) fn record_images(&self, session: &str, projection: &Projection) {
        let found = projection.order.iter().filter_map(|at| projection.specs.get(&at.id)?.annotations.as_ref());
        for image in found.flat_map(|annotations| &annotations.images) {
            if image.kind == ImageKind::Remote.as_str() && image.allowed {
                self.verdicts.record_shown(session, &image.src);
            }
        }
    }

    pub(super) fn projected(&self, projection: &Projection) -> (Vec<TranscriptRowRecord>, Vec<TranscriptRowItem>) {
        let out = Out(self.mask.as_ref());
        let rows = projection.rows.iter().map(|row| wire_rows::record(&out, row)).collect();
        let item =
            |at: &fugue_transcript::ItemRef| wire_rows::item(&out, at, projection.specs.get(&at.id), projection.messages.get(&at.id));
        (rows, projection.order.iter().map(item).collect())
    }

    pub(super) async fn rows(&self, request: &TranscriptRowsRequest) -> Result<TranscriptRowsResponse, Error> {
        not_negative(request.before_sequence)?;
        let session = request.session_id.as_str();
        let row = self.store.snapshot(session).await.map_err(session_error)?;
        let cursor = Cursor {
            before: request.before_sequence,
            limit: usize::try_from(request.limit).unwrap_or(usize::MAX),
            from: request.from_sequence,
            turn_of: request.turn_of_sequence,
        };
        let window = self.read_window(session, cursor).await?;
        // The response is masked while it is built, so the vault is looked at once it is whole: a
        // lock drops the protected values, and what was masked after it is thrown away.
        if let Some(epoch) = self.read_epoch().await? {
            match self.rows_of(&row, &window, false).await {
                Ok((response, projection)) if self.still(&epoch) => {
                    self.record_images(session, &projection);
                    return Ok(response);
                }
                Ok(_) => {}
                Err(err) if locked_meanwhile(&err) => {}
                Err(err) => return Err(err),
            }
        }
        Ok(self.rows_of(&row, &window, true).await?.0)
    }

    async fn rows_of(&self, row: &Session, window: &Window, locked: bool) -> Result<(TranscriptRowsResponse, Projection), Error> {
        let (items, mut options) = self.input(row, window, locked).await?;
        options.running = window.at_tail && matches!(row.state.as_str(), "running" | "awaiting_approval");
        options.multi_agent_commands = multi_agent_commands(&row.vendor);
        options.zone = Some(self.zone.clone());
        options.vendor.clone_from(&row.vendor);
        let projection = project(&items, &options);
        let (rows, projected) = self.projected(&projection);
        let seq = |item: Option<&StoredItem>| item.map_or(0, |item| u64::try_from(item.sequence).unwrap_or(0));
        let response = TranscriptRowsResponse {
            rows,
            items: projected,
            has_more: window.has_more,
            next_before_sequence: window.items.first().filter(|_| window.has_more).map_or(0, |item| item.sequence),
            sequence: u64::try_from(row.last_sequence).unwrap_or(0),
            start_sequence: seq(window.items.first()),
            end_sequence: seq(window.items.last()),
            partial_turn: window.partial,
            ..Default::default()
        };
        Ok((response, projection))
    }
}
