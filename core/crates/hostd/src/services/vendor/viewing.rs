//! A stored session with what the host knows about it now.

use fugue_platform::redact::Secret;
use fugue_vendorstore::{Reading, Session as Record};

use super::failure::{public, Failed};
use super::recover::StopState;
use super::view::View;
use super::{start, VendorSessions};

/// The most titles one store call opens, so that it does not hold the storage thread for long.
const TITLE_BATCH: usize = 512;

impl VendorSessions {
    pub(super) async fn listed(&self, info: &Record) -> View {
        let title = self.transcripts.records().session_title(info).await;
        self.dressed(info, title).await
    }

    /// [`VendorSessions::listed`] of each of `records`, their titles read in batches: on a slow disk
    /// every store call waits behind a commit, so a list does not make one for each title. The vault
    /// is checked after the read, as each title is released. A batch that cannot be read lists its
    /// sessions with no title, as one title that cannot be read does.
    pub(super) async fn listed_all(&self, records: Vec<Record>) -> Vec<View> {
        let mut views = Vec::with_capacity(records.len());
        let mut records = records.into_iter();
        loop {
            let batch: Vec<Record> = records.by_ref().take(TITLE_BATCH).collect();
            if batch.is_empty() {
                break;
            }
            let read = if batch.iter().all(|info| info.title_payload_id.is_empty()) {
                None
            } else {
                let batch = batch.clone();
                let titles = move |reads: &Reading<'_>| Ok(batch.iter().map(|info| reads.session_title(info)).collect::<Vec<_>>());
                self.transcripts.records().reading(titles).await.ok()
            };
            let mut titles = read.unwrap_or_default().into_iter();
            for info in &batch {
                views.push(self.dressed(info, titles.next().flatten()).await);
            }
        }
        views
    }

    async fn dressed(&self, info: &Record, title: Option<Secret<String>>) -> View {
        let mut view = View::of(info);
        // Masked like every text that leaves the host: a value may be protected after the title
        // was stored. Without the protected values there is no title.
        if let Some(title) = title {
            view.title = self.released(title.reveal()).await;
        }
        view.model = self.released(&view.model).await;
        view.branch = self.released(&view.branch).await;
        view.worktree_path = self.released(&view.worktree_path).await;
        let block = self.resume_block(info);
        view.resumable = block.is_empty();
        if start::stopped(&info.state) {
            view.resume_block = block;
            view.resume_only = view.resumable && self.stop_state(info) == StopState::Leftover;
        }
        let activity = self.activity.get(&info.id);
        view.activity = activity.name;
        view.activity_thinking_tokens = activity.thinking_tokens;
        view.subagent_parent_item_id = activity.subagent_parent_item_id;
        view.subagent_events = activity.subagent_events;
        view.background_agents = activity.background_agents;
        // Also while a message is on its way to the vendor, before the state says `running`.
        if let Some(live) = self.live(&info.id) {
            let gate = live.gate();
            (view.own_turn, view.own_ending) = (gate.own.is_some(), gate.ending);
        }
        view
    }

    /// The view an RPC answers with.
    pub(super) async fn enriched(&self, info: &Record) -> View {
        let mut view = self.listed(info).await;
        if start::stopped(&info.state) {
            let outcome = self.transcripts.records().last_turn_outcome(&info.id).await;
            view.last_turn_unknown = outcome.is_ok_and(|outcome| outcome == "unknown");
        }
        view
    }

    /// [`VendorSessions::enriched`] of one session, all of it read in one store call: a composer
    /// read waits behind the writes of the running sessions once, not once for each part.
    pub(super) async fn view(&self, session: &str) -> Result<View, Failed> {
        let id = session.to_owned();
        let read = move |reads: &Reading<'_>| {
            let info = reads.snapshot(&id)?;
            let title = reads.session_title(&info);
            let outcome = start::stopped(&info.state).then(|| reads.last_turn_outcome(&info.id));
            let compactable = (info.state == "ready").then(|| reads.compactable(&info.id).ok()).flatten();
            Ok((info, title, outcome, compactable))
        };
        let (info, title, outcome, compactable) = self.transcripts.records().reading(read).await.map_err(|err| public(&err))?;
        let mut view = self.dressed(&info, title).await;
        view.last_turn_unknown = outcome.is_some_and(|outcome| outcome.is_ok_and(|outcome| outcome == "unknown"));
        view.compactable = compactable;
        Ok(view)
    }
}
