//! `TranscriptSubagents` and `TranscriptSubagentRows`: the runs of a session and one run's own
//! transcript. The port of `internal/app/transcript_rows_subagents.go`.
//!
//! ADR 0010: every string the extraction returns is masked again on the way out.

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_transcript::{extract_subagents, RowItem, SubagentPage, SubagentRun, SUBAGENT_WORDING};
use fugue_vendorstore::{Session, StoredItem};

use super::rows::{has_no_process, show_cut_off};
use super::wire::{i32_of, u64_of};
use super::wire_rows::Out;
use super::{locked_meanwhile, not_negative, session_error, window::WINDOW_CAP, Transcripts};

const RELATED_CAP: usize = 20_000;

fn vendor_label(vendor: &str) -> &'static str {
    match vendor {
        "claude" => "Claude",
        "codex" => "Codex",
        "agy" => "Antigravity",
        _ => "Session",
    }
}

fn wording() -> pb::TranscriptSubagentWording {
    macro_rules! copied {
        ($($field:ident),*) => {
            pb::TranscriptSubagentWording { $($field: SUBAGENT_WORDING.$field.to_owned(),)* ..Default::default() }
        };
    }
    copied!(
        title,
        back_label,
        empty_title,
        empty_description,
        prompt_label,
        model_prefix,
        final_report_label,
        empty_running_title,
        empty_running_description,
        empty_idle_title,
        empty_idle_description,
        running_label,
        background_label,
        stop_label,
        jump_to_latest_label
    )
}

fn run_message(out: &Out<'_>, run: &SubagentRun, vendor: &str) -> pb::TranscriptSubagentRun {
    let now = run.now.as_ref().map(|now| pb::TranscriptNowBar {
        mode: now.mode.to_owned(),
        warning: now.warning,
        label: out.text(&now.label),
        object: out.text(&now.object),
        more: now.more,
        tooltip: out.text(&now.tooltip),
        more_label: out.text(&now.more_label),
        ..Default::default()
    });
    let avatar = pb::TranscriptSubagentAvatar {
        initial: out.text(&run.avatar.initial),
        tint: i32_of(i64::from(run.avatar.tint)),
        status: run.avatar.status.to_owned(),
        ..Default::default()
    };
    pb::TranscriptSubagentRun {
        id: run.id.clone(),
        task_id: run.task_id.clone(),
        title: out.text(&run.title),
        prompt: out.text(&run.prompt),
        output: out.text(&run.output),
        phase: run.phase.as_str().to_owned(),
        status_line: out.text(&run.status_line),
        danger: run.danger,
        step_count: run.step_count,
        duration_millis: run.duration_millis,
        active_tool: out.text(&run.active_tool),
        background: run.background,
        running_step_ids: run.running_steps.clone(),
        child_item_ids: run.child_ids.clone(),
        now: now.map_or_else(Default::default, Into::into),
        avatar: avatar.into(),
        phase_label: run.phase_label.to_owned(),
        agent_label: out.text(format!("{} {}", vendor_label(vendor), run.model).trim()),
        ..Default::default()
    }
}

impl Transcripts {
    /// What `build` makes of the items of `stored`. It masks as it goes, so the vault is looked at
    /// once it is done: after a lock, or a vault locked already, it is made of locked items.
    async fn made_of<T>(&self, row: &Session, stored: &[StoredItem], build: impl Fn(&[RowItem]) -> Result<T, Error>) -> Result<T, Error> {
        let session = row.id.as_str();
        if let Some(epoch) = self.read_epoch().await? {
            match self.row_items(session, stored, false).await {
                Ok(mut items) => {
                    show_cut_off(&row.state, &mut items);
                    let made = build(&items);
                    if self.still(&epoch) {
                        return made;
                    }
                }
                Err(err) if locked_meanwhile(&err) => {}
                Err(err) => return Err(err),
            }
        }
        let mut items = self.row_items(session, stored, true).await?;
        show_cut_off(&row.state, &mut items);
        build(&items)
    }

    pub(super) async fn subagents(&self, session: &str, fallback: i64) -> Result<pb::TranscriptSubagentsResponse, Error> {
        let row = self.store.snapshot(session).await.map_err(session_error)?;
        let stored = self.store.subagent_related(session, RELATED_CAP).await?;
        // What a client counts from elsewhere is over with the process.
        let fallback = if has_no_process(&row.state) { 0 } else { fallback };
        let response = |items: &[RowItem]| {
            let view = extract_subagents(items, fallback);
            let out = Out(self.mask.as_ref());
            Ok(pb::TranscriptSubagentsResponse {
                runs: view.runs.iter().map(|run| run_message(&out, run, &row.vendor)).collect(),
                total: view.total,
                active_count: view.active_count,
                failed_count: view.failed,
                headline: out.text(&view.headline),
                tooltip: out.text(&view.tooltip),
                aria_label: out.text(&view.aria_label),
                overflow: view.overflow,
                overflow_label: out.text(&view.overflow_label),
                wording: wording().into(),
                ..Default::default()
            })
        };
        self.made_of(&row, &stored, response).await
    }

    pub(super) async fn subagent_rows(
        &self,
        request: &pb::TranscriptSubagentRowsRequest,
    ) -> Result<pb::TranscriptSubagentRowsResponse, Error> {
        not_negative(request.before_sequence)?;
        let (session, run) = (request.session_id.as_str(), request.subagent_item_id.as_str());
        let row = self.store.snapshot(session).await.map_err(session_error)?;
        let asked = usize::try_from(request.limit).unwrap_or(usize::MAX).min(500);
        let limit = if asked == 0 { WINDOW_CAP } else { asked };
        let missing = || Error::new(Code::TranscriptItemNotFound, "the subagent run does not exist in this session");
        let stored = self.store.subagent_run(session, run, request.before_sequence, limit).await?.ok_or_else(missing)?;
        let page = SubagentPage { older: request.before_sequence > 0, more: stored.truncated };
        let oldest = stored.items.iter().filter(|item| item.id != run).map(|item| item.sequence).min().unwrap_or(0);
        let response = |items: &[RowItem]| {
            let view = extract_subagents(items, 0);
            let projection = view.transcript(run, Some(self.zone.clone()), page).ok_or_else(missing)?;
            let (rows, projected) = self.projected(&projection);
            let response = pb::TranscriptSubagentRowsResponse {
                rows,
                items: projected,
                has_more: stored.truncated,
                next_before_sequence: if stored.truncated { i64::try_from(u64_of(oldest)).unwrap_or(0) } else { 0 },
                wording: wording().into(),
                ..Default::default()
            };
            Ok((response, projection))
        };
        let (response, projection) = self.made_of(&row, &stored.items, response).await?;
        self.record_images(session, &projection);
        Ok(response)
    }
}
