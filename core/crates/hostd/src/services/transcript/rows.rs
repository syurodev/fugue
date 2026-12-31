//! `TranscriptRows`: the stored window with what is streaming, projected into rows. The port of
//! `internal/app/transcript_rows.go`, `transcript_rows_live.go` and `transcript_rows_resume.go`.

use std::collections::{HashMap, HashSet};

use fugue_platform::errcode::Error;
use fugue_proto::generated::fugue::transcript::v1::{
    TranscriptRowItem, TranscriptRowRecord, TranscriptRowsRequest, TranscriptRowsResponse,
};
use fugue_transcript::{parse_row_time, project, turn_that_runs, Kind, ProjectOptions, Projection, RowItem};
use fugue_urlpolicy::Kind as ImageKind;
use fugue_vendorstore::{Reading, StoredItem};

use super::gather::{gather, Gathered};
use super::read::{values_changing, MASK_ATTEMPTS};
use super::waiting::draw_waiting;
use super::window::Cursor;
use super::wire_rows::{self, Out};
use super::{locked_meanwhile, not_negative, session_error, Transcripts};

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

/// The subagent items each task of the window or the cut turn belongs to.
fn known_parents(tasks: &HashSet<String>, candidates: &[StoredItem]) -> HashMap<String, String> {
    let mut parents = HashMap::new();
    for item in candidates {
        if tasks.contains(&item.id) {
            parents.insert(item.id.clone(), item.id.clone());
        }
        let task = &item.metadata.task_id;
        if Kind::parse(&item.kind) == Kind::Subagent && tasks.contains(task) {
            parents.entry(task.clone()).or_insert_with(|| item.id.clone());
        }
    }
    parents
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
        let mut views = if locked { Vec::new() } else { self.views_for(session, stored).await? }.into_iter();
        let live =
            if locked { HashMap::new() } else { self.live_of(session).map(|live| live.views(self.mask.generation())).unwrap_or_default() };
        let mut items = Vec::with_capacity(stored.len());
        for stored in stored {
            let mut item = wire_rows::row_item(stored, views.next(), locked)?;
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

    /// The streaming items that are not stored, oldest first.
    pub(super) fn live_items(&self, session: &str, unstored: &HashSet<String>, window: &[RowItem]) -> Vec<RowItem> {
        let Some(live) = self.live_of(session) else { return Vec::new() };
        let mut views: Vec<_> =
            live.views(self.mask.generation()).into_iter().filter(|(id, v)| unstored.contains(id) && v.kind != Kind::Unknown).collect();
        views.sort_by_key(|(_, live)| live.arrival);
        // What streams is of the turn that runs, which need not be that of the last item.
        let turn = turn_that_runs(window).unwrap_or("live");
        let arrived = |at| parse_row_time(&fugue_platform::clock::rfc3339_utc(at));
        let mut out = Vec::new();
        for (id, live) in views {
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
        out
    }

    /// The items and options of one projection, read either open or locked. Only the views of an
    /// open one are still read from the store.
    async fn input(&self, gathered: &Gathered, locked: bool) -> Result<(Vec<RowItem>, ProjectOptions), Error> {
        let Gathered { row, window, parents, tasks, unstored, waiting, runs } = gathered;
        let session = row.id.as_str();
        // The waiting messages are drawn by a window that reaches the tail alone.
        let drawn: &[StoredItem] = if window.at_tail { waiting } else { &[] };
        // One read of all their views.
        let stored = [window.items.as_slice(), drawn, runs].concat();
        let mut items = self.row_items(session, &stored, locked).await?;
        let mut resumed = items.split_off(window.items.len() + drawn.len());
        let drawn = items.split_off(window.items.len());
        let mut options = ProjectOptions { partial_turn: window.partial, open_tail_turn: window.open_tail, ..ProjectOptions::default() };
        if window.partial {
            let older = |item: &StoredItem| {
                let mut row = wire_rows::row_item(item, None, false)?;
                (row.created_at, row.updated_at) = (None, None);
                Ok::<_, Error>(row)
            };
            options.older = window.older.iter().map(older).collect::<Result<_, _>>()?;
        }
        options.known_parents = known_parents(tasks, parents);
        if window.at_tail && !locked {
            let live = self.live_items(session, unstored, &items);
            items.extend(live);
        }
        draw_waiting(&mut items, waiting, drawn);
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

    pub(in crate::services) async fn rows(&self, request: &TranscriptRowsRequest) -> Result<TranscriptRowsResponse, Error> {
        not_negative(request.before_sequence)?;
        let session = request.session_id.as_str();
        let cursor = Cursor {
            before: request.before_sequence,
            limit: usize::try_from(request.limit).unwrap_or(usize::MAX),
            from: request.from_sequence,
            turn_of: request.turn_of_sequence,
        };
        let (id, live) = (session.to_owned(), self.live_of(session));
        let read = move |reads: &Reading<'_>| gather(reads, &id, cursor, live.as_ref());
        let gathered = self.store.reading(read).await.map_err(session_error)?;
        // The response is masked while it is built, so the vault is looked at once it is whole: a
        // lock drops the protected values, and what was masked after it is thrown away.
        if let Some(epoch) = self.read_epoch().await? {
            match self.rows_of(&gathered, false).await {
                Ok((response, projection)) if self.still(&epoch) => {
                    self.record_images(session, &projection);
                    return Ok(response);
                }
                Ok(_) => {}
                Err(err) if locked_meanwhile(&err) => {}
                Err(err) => return Err(err),
            }
        }
        Ok(self.rows_of(&gathered, true).await?.0)
    }

    async fn rows_of(&self, gathered: &Gathered, locked: bool) -> Result<(TranscriptRowsResponse, Projection), Error> {
        let (row, window) = (&gathered.row, &gathered.window);
        let (items, mut options) = self.input(gathered, locked).await?;
        options.running = window.at_tail && matches!(row.state.as_str(), "running" | "awaiting_approval");
        options.tail = window.at_tail;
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
