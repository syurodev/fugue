//! A stored session with what the host knows about it now.

use fugue_platform::redact::Secret;
use fugue_vendorstore::{Reading, Session as Record};

use super::failure::{public, Failed};
use super::recover::StopState;
use super::view::View;
use super::{start, VendorSessions};

impl VendorSessions {
    pub(super) async fn listed(&self, info: &Record) -> View {
        let title = self.transcripts.records().session_title(info).await;
        self.dressed(info, title).await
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
