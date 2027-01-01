//! The windows' share of the followed sessions (FUG-430): each window reports the sessions it shows, the store follows their union
//! (`shown_union.rs`) and keeps one pane per session, a window that would pass the app-wide cap is refused whole, and a session the
//! host stops listing is announced to every window.

use fugue_hostlink::{FollowRefused, LinkState};
use gpui::{Context, Entity};

use crate::agent_store::AgentStore;
use crate::composer::ComposerStore;
use crate::layout::LayoutStore;
use crate::shown_union::WindowKey;
use crate::store::{SessionStore, SessionsGone};

impl SessionStore {
    /// The set of sessions one window shows in its Session slots. The link follows the union of every window's set, and each
    /// session of it has one pane (a transcript and a composer) however many windows show it. A set that would push the union
    /// over `MAX_FOLLOWED` is refused whole: nothing changes and `follow_refused` says so for that window.
    pub fn show_sessions(&mut self, window: WindowKey, ids: &[String], cx: &mut Context<Self>) -> Result<(), FollowRefused> {
        let runs = self.shown.runs(window);
        self.show_with_runs(window, ids, &runs, cx)
    }

    /// `show_sessions`, with the sessions the window needs only for subagent runs (FUG-712). Those are followed while there
    /// is room and give way to any session a window shows, so they never cause a refusal.
    pub fn show_with_runs(
        &mut self,
        window: WindowKey,
        ids: &[String],
        runs: &[String],
        cx: &mut Context<Self>,
    ) -> Result<(), FollowRefused> {
        let result = self.shown.set(window, ids, runs);
        match &result {
            Err(refused) => {
                self.refused.retain(|(by, _)| *by != window);
                self.refused.push((window, refused.clone()));
            }
            Ok(()) => {
                self.refused.retain(|(by, _)| *by != window);
                self.follow_union(cx);
            }
        }
        cx.notify();
        result
    }

    /// A closing window leaves the text it had typed for a session nobody else shows, so it is back when the session is shown again.
    pub fn keep_closing_text(&mut self, window: WindowKey, id: &str, text: String) {
        if !self.shown.shown_beyond(window, id) {
            self.panes.keep_text(id, text);
        }
    }

    /// A window opened: its layout, draft composer and agent requests get the host's answers meant for them.
    pub(crate) fn register_window(
        &mut self,
        cx: &mut Context<Self>,
        window: WindowKey,
        layout: &Entity<LayoutStore>,
        draft: &Entity<ComposerStore>,
        agent: &Entity<AgentStore>,
    ) {
        // A window opened while the link is down asks for no watch either.
        let online = matches!(self.link, LinkState::Connected { .. });
        agent.update(cx, |agent, _| agent.set_online(online));
        self.layouts.push((window, layout.clone()));
        self.drafts.push((window, draft.clone()));
        self.agents.push((window, agent.clone()));
    }

    pub(crate) fn live_agents(&self) -> Vec<Entity<AgentStore>> {
        self.agents.iter().map(|(_, agent)| agent.clone()).collect()
    }

    pub(crate) fn live_layouts(&self) -> Vec<Entity<LayoutStore>> {
        self.layouts.iter().map(|(_, layout)| layout.clone()).collect()
    }

    pub(crate) fn live_drafts(&self) -> Vec<Entity<ComposerStore>> {
        self.drafts.iter().map(|(_, draft)| draft.clone()).collect()
    }

    /// A window is gone: what only it showed is not followed any more.
    pub(crate) fn release_window(&mut self, window: WindowKey, cx: &mut Context<Self>) {
        self.shown.release(window);
        self.pulls.close(window);
        self.refused.retain(|(by, _)| *by != window);
        self.layouts.retain(|(by, _)| *by != window);
        self.drafts.retain(|(by, _)| *by != window);
        // The window's watch ends with it.
        for (_, agent) in self.agents.iter().filter(|(by, _)| *by == window) {
            agent.update(cx, |agent, cx| agent.watch(None, &[], cx));
        }
        self.agents.retain(|(by, _)| *by != window);
        self.follow_union(cx);
        cx.notify();
    }

    /// Makes the union of the windows' sets the shown panes, and pins them in the tree reads.
    fn follow_union(&mut self, cx: &mut Context<Self>) {
        let union = self.shown.union();
        // The union is under the cap by construction, so the panes take it.
        if self.panes.show(&union, cx).is_ok() {
            self.pulls.keep_rows(&union);
            // The host pins every shown session in its tree answers, so a slot keeps its title and workspace.
            let reads = self.tree.set_shown(&union);
            self.reads(reads, cx);
        }
    }

    /// The last set `window` asked for that was refused for being too many, until it asks for one that is taken or this is
    /// dismissed. A refusal that came from the link thread belongs to every window.
    pub fn follow_refused(&self, window: WindowKey) -> Option<&FollowRefused> {
        let own = self.refused.iter().find(|(by, _)| *by == window).map(|(_, refused)| refused);
        own.or(self.link_refused.as_ref())
    }

    /// The shown sessions the host no longer lists (deleted or archived): every window is told, so its slots show a
    /// placeholder (`SessionsGone`).
    pub fn reap_gone_sessions(&mut self, cx: &mut Context<Self>) {
        let (gone, reads) = self.tree.reap();
        self.reads(reads, cx);
        for id in &gone {
            self.panes.forget_files(id, cx);
        }
        if !gone.is_empty() {
            self.live_agents().iter().for_each(|agent| agent.update(cx, |agent, cx| agent.forget_sessions(&gone, cx)));
            cx.emit(SessionsGone { session_ids: gone });
        }
    }

    pub fn dismiss_follow_refused(&mut self, window: WindowKey, cx: &mut Context<Self>) {
        if self.follow_refused(window).is_some() {
            self.refused.retain(|(by, _)| *by != window);
            self.link_refused = None;
            cx.notify();
        }
    }
}
