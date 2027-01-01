//! What belongs to one main window (FUG-430), next to the app-wide `SessionStore` (the link, the vault gate, the session
//! tree, the panes of the followed sessions, preferences, approvals). A window owns its saved layout (under its own window
//! id), the new-session draft and its composer, and the row it highlights in the sidebar. The grid and the slot to session
//! map are the app's `GridModel`, kept by the window's frame.
//!
//! A window reports the sessions it shows to the store, which follows the union of every window's set. When the window is
//! released its sessions stop counting.

use fugue_hostlink::LinkState;
use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, Subscription};

use crate::agent_store::AgentStore;
use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_model::Target;
use crate::layout::LayoutStore;
use crate::shown_union::WindowKey;
use crate::store::{NewSessionAsked, SessionRowOpened, SessionStartedByDraft, SessionStore};

pub struct WindowState {
    key: WindowKey,
    store: Entity<SessionStore>,
    layout: Entity<LayoutStore>,
    /// The new-session draft's composer: one per window, because a draft belongs to no session.
    draft_composer: Entity<ComposerStore>,
    /// What an agent asks this window to show (FUG-514).
    agent: Entity<AgentStore>,
    /// The workspace of the new-session draft shown in place of a session, when one is open.
    draft: Option<String>,
    /// The session this window's sidebar lights: the session of its active Session slot.
    highlight: Option<String>,
    /// The session a draft started but could not send its first prompt to.
    unsent: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SessionRowOpened> for WindowState {}
impl EventEmitter<NewSessionAsked> for WindowState {}
impl EventEmitter<SessionStartedByDraft> for WindowState {}

impl WindowState {
    /// The state of a window that holds `window_id` from the pool. It reads that id's saved layout once the link is up (now, when
    /// the link already is).
    pub fn new(window_id: &str, store: Entity<SessionStore>, cx: &mut Context<Self>) -> Self {
        let host = store.read(cx).host.clone();
        let layout = cx.new(|_| LayoutStore::new(window_id, host.clone()));
        let draft_composer = cx.new(|_| ComposerStore::new(host.clone()));
        if matches!(store.read(cx).link(), LinkState::Connected { .. }) {
            layout.update(cx, |layout, cx| layout.connected(cx));
        }
        let key = WindowKey::new(cx.entity_id().as_u64());
        let vault = store.read(cx).vault().clone();
        let agent = cx.new(|_| AgentStore::new(key, host, vault));
        store.update(cx, |store, cx| store.register_window(cx, key, &layout, &draft_composer, &agent));
        let on_draft = cx.subscribe(&draft_composer, |this, _, event: &ComposerEvent, cx| match event {
            ComposerEvent::Handoff(handoff) => {
                let handoff = (**handoff).clone();
                this.unsent = Some(handoff.session_id.clone());
                this.store.update(cx, |store, cx| store.hand_off(handoff, cx));
            }
            ComposerEvent::Open(id) => {
                this.draft = None;
                let accepted = this.unsent.take().as_ref() != Some(id);
                cx.emit(SessionStartedByDraft { session_id: id.clone(), accepted });
                // Runs after the app has placed the session: a pane it did not make by now does not send by itself.
                let store = this.store.clone();
                cx.defer(move |cx| store.update(cx, |store, _| store.panes.drop_adopted_sends()));
                cx.notify();
            }
            ComposerEvent::Clear { .. } | ComposerEvent::Restore { .. } | ComposerEvent::Typed { .. } => {}
            // A caret menu's answer is the view's.
            ComposerEvent::Menu { .. } | ComposerEvent::CommandsStale => {}
        });
        let released = store.clone();
        let on_release = cx.on_release(move |_, cx| released.update(cx, |store, cx| store.release_window(key, cx)));
        Self {
            key,
            store,
            layout,
            draft_composer,
            agent,
            draft: None,
            highlight: None,
            unsent: None,
            _subscriptions: vec![on_draft, on_release],
        }
    }

    /// The key this window reports its shown sessions under.
    pub fn key(&self) -> WindowKey {
        self.key
    }

    pub fn layout(&self) -> &Entity<LayoutStore> {
        &self.layout
    }

    pub fn draft_composer(&self) -> &Entity<ComposerStore> {
        &self.draft_composer
    }

    pub fn agent(&self) -> &Entity<AgentStore> {
        &self.agent
    }

    /// The workspace of the open draft: a new session is shown in place of the transcript.
    pub fn draft(&self) -> Option<&str> {
        self.draft.as_deref()
    }

    /// The session the sidebar lights in this window.
    pub fn highlighted(&self) -> Option<&str> {
        self.highlight.as_deref()
    }

    /// The sidebar's highlight for this window: the session of its active Session slot, or none. Nothing happens when it is
    /// already so.
    pub fn set_highlight(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.highlight.as_deref() == id {
            return;
        }
        let before = std::mem::replace(&mut self.highlight, id.map(str::to_owned));
        self.store.update(cx, |store, cx| store.window_highlighted(before.as_deref(), id, cx));
        cx.notify();
    }

    /// The workspace selected in this window: the highlighted session's, else the first one with an id.
    fn draft_workspace(&self, cx: &gpui::App) -> Option<String> {
        let store = self.store.read(cx);
        let tree = store.tree();
        let own = self.highlight.as_deref().and_then(|id| tree.find_session(id)).map(|(ws, _)| ws);
        own.filter(|ws| !ws.id.is_empty()).or_else(|| tree.workspaces().iter().find(|ws| !ws.id.is_empty())).map(|ws| ws.id.clone())
    }

    /// True when a draft can be opened: some workspace is known to hold it.
    pub fn can_open_draft(&self, cx: &gpui::App) -> bool {
        self.draft_workspace(cx).is_some()
    }

    /// The sidebar's New session: the draft of the workspace selected here. False when no workspace is known to hold it.
    pub fn open_draft(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(workspace) = self.draft_workspace(cx) else { return false };
        self.open_draft_in(workspace, cx)
    }

    /// The draft of this workspace: a workspace row's New session.
    pub fn open_draft_in(&mut self, workspace: String, cx: &mut Context<Self>) -> bool {
        self.draft = Some(workspace.clone());
        self.draft_composer.update(cx, |c, cx| c.want(Target::Draft(workspace), cx));
        cx.notify();
        true
    }

    /// A new session like another (the stopped banner's New session): the draft of that session's workspace, with its vendor,
    /// model, effort and root picked. False when the choice names no workspace.
    pub fn open_draft_like(&mut self, choice: fugue_hostlink::Choice, cx: &mut Context<Self>) -> bool {
        let workspace = choice.workspace_id.clone();
        if workspace.is_empty() {
            return false;
        }
        self.draft = Some(workspace.clone());
        self.draft_composer.update(cx, |c, cx| c.want_seeded(Target::Draft(workspace), choice, cx));
        cx.notify();
        true
    }

    /// The draft is not shown any more (its slot took a session or was closed).
    pub fn close_draft(&mut self, cx: &mut Context<Self>) {
        if self.draft.take().is_some() {
            cx.notify();
        }
    }

    /// The user asked for a new session on a workspace's row: the frame finds the draft its slot.
    pub fn new_session_asked(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        cx.emit(NewSessionAsked { workspace_id });
    }

    /// The user opened a session from this window's sidebar: the frame places it in the grid.
    pub fn row_opened(&mut self, session_id: String, beside: bool, cx: &mut Context<Self>) {
        cx.emit(SessionRowOpened { session_id, beside });
    }
}
