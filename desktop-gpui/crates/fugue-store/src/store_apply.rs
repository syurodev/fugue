//! The store's bridge from the link: the updates the link thread sends are applied on the UI thread and turned into
//! changes of the tree, the panes and the module stores, and the tree's reads are sent back. A continuation of `store.rs`.

use std::time::Duration;

use fugue_hostlink::{
    AgentUpdate, CodeCommand, CodeUpdate, Command, ComposerUpdate, LayoutUpdate, LinkState, RowsUpdate, SubagentsUpdate, TreeCommand,
    TreeUpdate, Update,
};
use gpui::{Context, EventEmitter, Task};
use tokio::sync::mpsc::Receiver;

use crate::session_tree_model::{Read, Signal, SETTLE};
use crate::store::SessionStore;

const AGE_REFRESH: Duration = Duration::from_secs(60);

/// What the host answers the Code slots; each takes what is its own.
impl EventEmitter<CodeUpdate> for SessionStore {}

impl SessionStore {
    /// Applies the link's updates on the UI thread, for as long as the link lives.
    pub(crate) fn watch(mut updates: Receiver<Update>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                if this.update(cx, |store, cx| store.apply(update, cx)).is_err() {
                    return;
                }
            }
        })
    }

    pub(crate) fn age_timer(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGE_REFRESH).await;
            if this.update(cx, |store, cx| store.read_again(cx)).is_err() {
                return;
            }
        })
    }

    /// Sends the reads a transition asked for. With no host (the demo) there are none.
    pub(crate) fn send_reads(&self, reads: Vec<Read>) {
        let Some(host) = &self.host else { return };
        for read in reads {
            let command = match read {
                Read::Workspaces => TreeCommand::Workspaces,
                Read::Tree(request) => TreeCommand::Tree(request),
                Read::Search(request) => TreeCommand::Search(request),
            };
            host.send(Command::SessionTree(command));
        }
    }

    /// Puts a link under the store; what comes back gives the Code slot's commands sent since it was
    /// last asked.
    #[cfg(any(test, feature = "test-support"))]
    pub fn watch_code(&mut self) -> impl FnMut() -> Vec<CodeCommand> {
        let (handle, mut sent) = fugue_hostlink::Handle::watched();
        self.host = Some(handle);
        move || {
            let mut code = Vec::new();
            while let Ok(command) = sent.try_recv() {
                if let Command::Code(command) = command {
                    code.push(command);
                }
            }
            code
        }
    }

    /// Makes the pane of `session_id` say it is of `workspace_id`, as the host does.
    #[cfg(any(test, feature = "test-support"))]
    pub fn place_pane(&mut self, session_id: &str, workspace_id: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(session_id) else { return };
        let mut state = fugue_hostlink::SessionComposer::default();
        state.session.workspace_id = workspace_id.to_owned();
        let update = ComposerUpdate::State { seq: u64::MAX, session_id: session_id.to_owned(), result: Ok(Box::new(state)) };
        pane.composer.update(cx, |composer, cx| composer.apply(update, cx));
    }

    /// The Code slot's reads, links and watched files (FUG-496).
    pub fn send_code(&self, commands: impl IntoIterator<Item = CodeCommand>) {
        let Some(host) = &self.host else { return };
        for command in commands {
            host.send(Command::Code(command));
        }
    }

    pub(crate) fn send_tree(&self, command: Option<TreeCommand>) {
        if let (Some(host), Some(command)) = (&self.host, command) {
            host.send(Command::SessionTree(command));
        }
    }

    /// The age timer: the trees are read again, the workspace list is not.
    pub(crate) fn read_again(&mut self, cx: &mut Context<Self>) {
        let reads = self.tree.signal(Signal::Trees);
        self.reads(reads, cx);
    }

    /// Sends reads, and starts the settle wait when the tree asks for one: a round that ended with signals
    /// waiting does not start the next one until `SETTLE` has passed.
    pub(crate) fn reads(&mut self, reads: Vec<Read>, cx: &mut Context<Self>) {
        self.send_reads(reads);
        if self.tree.take_settle() {
            self._settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SETTLE).await;
                this.update(cx, |store, cx| {
                    let reads = store.tree.settled();
                    store.reads(reads, cx);
                })
                .ok();
            }));
        }
    }

    pub(crate) fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Link(state) => {
                if matches!(state, LinkState::NotRunning | LinkState::Untrusted(_) | LinkState::VersionMismatch { .. }) {
                    self.tree.clear();
                    self._first_wait = None;
                }
                let came_back = matches!(state, LinkState::Connected { .. }) && !matches!(self.link, LinkState::Connected { .. });
                self.link = state;
                let online = matches!(self.link, LinkState::Connected { .. });
                self.live_agents().iter().for_each(|agent| agent.update(cx, |agent, _| agent.set_online(online)));
                self.panes.set_offline(!matches!(self.link, LinkState::Connected { .. }), cx);
                if !matches!(self.link, LinkState::Connected { .. }) {
                    self.database.update(cx, |d, cx| d.disconnected(cx));
                }
                if came_back {
                    // A host that restarted may have locked; the old answer no longer counts.
                    self.vault.update(cx, |v, cx| v.reconnected(cx));
                    self.database.update(cx, |d, cx| d.reconnected(cx));
                    for draft in self.live_drafts() {
                        draft.update(cx, |c, cx| c.reconnected(cx));
                    }
                    self.panes.reconnected(cx);
                    self.approvals.update(cx, |a, cx| a.reconnected(cx));
                    self.preferences.update(cx, |p, cx| p.connected(cx));
                    for layout in self.live_layouts() {
                        layout.update(cx, |l, cx| l.connected(cx));
                    }
                    self.workspace_config.update(cx, |w, cx| w.reconnected(cx));
                    let reads = self.tree.reconnected();
                    self.send_reads(reads);
                    self.pulls.reconnected();
                }
            }
            Update::Tree(TreeUpdate::Pulls { seq, session_id, result }) => {
                self.pulls_answered(seq, &session_id, result.map(|p| *p), cx);
            }
            Update::Tree(TreeUpdate::PullsChanged) => self.pulls_changed(),
            Update::Tree(TreeUpdate::Search { seq, workspace_id, result }) => {
                if self.tree.on_search(seq, &workspace_id, result.map(|t| *t)) {
                    self._search_settle = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(SETTLE).await;
                        this.update(cx, |store, _| {
                            let reads = store.tree.search_settled();
                            store.send_reads(reads);
                        })
                        .ok();
                    }));
                }
                cx.notify();
            }
            Update::Tree(update) => {
                if let TreeUpdate::Tree { workspace_id, result: Ok(tree), .. } = &update {
                    let filtered = !self.tree.query().is_empty();
                    if self.tree.turns.answered(workspace_id, tree, filtered) {
                        cx.emit(crate::turn_watch::TurnsEnded { workspace_id: workspace_id.clone() });
                    }
                }
                if let TreeUpdate::Signal { workspaces, interaction } = &update {
                    if *interaction {
                        self.approvals.update(cx, |a, cx| a.signal(cx));
                    }
                    // The same topics say the open session's state moved, and a draft's workspace may have changed.
                    let workspaces = *workspaces;
                    for command in self.pulls.signal() {
                        self.send_tree(Some(command));
                    }
                    self.panes.signal(cx);
                    for draft in self.live_drafts() {
                        draft.update(cx, |c, cx| {
                            c.signal(cx);
                            if workspaces {
                                c.workspaces_changed(cx);
                            }
                        });
                    }
                }
                let reads = match update {
                    TreeUpdate::Signal { workspaces, .. } => self.tree.signal(if workspaces { Signal::Workspaces } else { Signal::Trees }),
                    TreeUpdate::Workspaces { seq, result } => self.tree.on_workspaces(seq, result),
                    TreeUpdate::Tree { seq, workspace_id, asked, result } => {
                        self.tree.answered(asked, seq, &workspace_id, result.map(|t| *t))
                    }
                    // Taken by the arms above.
                    TreeUpdate::Pulls { .. } | TreeUpdate::Search { .. } | TreeUpdate::PullsChanged => Vec::new(),
                };
                self.reads(reads, cx);
                self.select_first_if_none(cx);
                self.limit_first_wait(cx);
            }
            Update::Rows(update) => {
                // Only a window brings rows; the other answers fill in what a row already names.
                let window = match &update {
                    RowsUpdate::Window { session_id, .. } => Some(session_id.clone()),
                    _ => None,
                };
                self.panes.rows(update, cx);
                if let Some(session_id) = window {
                    self.want_row_pulls(&session_id, cx);
                }
            }
            Update::Subagents(update) => {
                let (SubagentsUpdate::List { session_id, .. } | SubagentsUpdate::Rows { session_id, .. }) = &update;
                let session_id = session_id.clone();
                self.panes.subagents(update, cx);
                self.want_row_pulls(&session_id, cx);
            }
            Update::Controls(update) => self.panes.controls(update, cx),
            Update::Live { session_id, live } => self.panes.live_change(&session_id, live, cx),
            Update::Composer(update) => {
                // A draft's answer names the composer that asked (its requester token) and goes to that one only, so a pick or a
                // start in one window never changes another window's draft.
                if let Some(draft) = self.panes.composer(update, cx) {
                    let requester = match &draft {
                        ComposerUpdate::Draft { requester, .. }
                        | ComposerUpdate::Menu { requester, .. }
                        | ComposerUpdate::Checked { requester, .. }
                        | ComposerUpdate::Started { requester, .. } => Some(*requester),
                        _ => None,
                    };
                    let asker = self.live_drafts().into_iter().find(|composer| Some(composer.read(cx).requester()) == requester);
                    if let Some(composer) = asker {
                        composer.update(cx, |c, cx| c.apply(draft, cx));
                    }
                }
            }
            Update::FollowRefused(refused) => self.link_refused = Some(refused),
            // Each window's Code slot takes what is its own.
            Update::Code(update) => cx.emit(update),
            // Each window takes its own. Nothing arrives behind the vault.
            Update::Agent(update) => {
                let (AgentUpdate::Request { owner, .. } | AgentUpdate::Got { owner, .. }) = &update;
                let owner = self.live_agents().into_iter().find(|agent| agent.read(cx).key().raw() == *owner);
                if let Some(agent) = owner.filter(|_| !(self.is_live() && self.vault_blocks(cx))) {
                    agent.update(cx, |agent, cx| agent.apply(update, cx));
                }
            }
            Update::Approvals(update) => self.approvals.update(cx, |a, cx| a.apply(update, cx)),
            Update::Preferences(update) => {
                self.preferences.update(cx, |p, cx| p.apply(update, cx));
                self.follow_sidebar_view(cx);
            }
            // Each answer names its window's record; a window that is gone has nobody to take it.
            Update::Layout(update) => {
                let (LayoutUpdate::Loaded { owner, .. } | LayoutUpdate::Saved { owner, .. }) = &update;
                let owner = self.live_layouts().into_iter().find(|layout| layout.read(cx).owner() == *owner);
                if let Some(layout) = owner {
                    layout.update(cx, |l, cx| l.apply(update, cx));
                }
            }
            Update::WorkspaceConfig(update) => self.workspace_config.update(cx, |w, cx| w.apply(update, cx)),
            Update::Accounts(update) => self.accounts.update(cx, |a, cx| a.apply(update, cx)),
            Update::Database(update) => self.database.update(cx, |d, cx| d.apply(update, cx)),
            Update::Vault(update) => {
                self.vault.update(cx, |v, cx| v.apply(update, cx));
                match self.vault.read(cx).state().phase {
                    crate::VaultPhase::Locked => {
                        self.tree_behind_lock = true;
                        self.database.update(cx, |d, cx| d.set_vault_locked(true, cx));
                        self.panes.set_vault_locked(true, cx);
                        self.live_drafts().iter().for_each(|d| d.update(cx, |c, cx| c.set_vault_locked(true, cx)));
                        self.approvals.update(cx, |a, cx| a.vault_locked(cx));
                        if let Some(diagrams) = crate::diagrams(cx) {
                            diagrams.update(cx, |d, cx| d.lock(cx));
                        }
                    }
                    crate::VaultPhase::Unlocked => {
                        self.pulls_unlocked();
                        self.database.update(cx, |d, cx| d.set_vault_locked(false, cx));
                        self.panes.set_vault_locked(false, cx);
                        self.live_drafts().iter().for_each(|d| d.update(cx, |c, cx| c.set_vault_locked(false, cx)));
                        if std::mem::take(&mut self.tree_behind_lock) {
                            let reads = self.tree.titles_back().unwrap_or_else(|| self.tree.signal(Signal::Trees));
                            self.reads(reads, cx);
                        }
                    }
                    // Not read yet, unreadable or not set up: nothing says that anything opened.
                    _ => {}
                }
                // Before the frame hears of it, so that what waited for this state is held when the frame looks.
                self.live_agents().iter().for_each(|agent| agent.update(cx, |agent, cx| agent.status_read(cx)));
                // A lock keeps nothing of a request; a vault that is merely not read yet holds none either, and leaves
                // what screens were given for the frame to judge.
                if self.is_live() && self.vault_blocks(cx) {
                    let locked = self.vault.read(cx).state().phase == crate::VaultPhase::Locked;
                    self.live_agents().iter().for_each(|agent| {
                        agent.update(cx, |agent, cx| if locked { agent.vault_changed(cx) } else { agent.drop_held(cx) });
                    });
                }
                // The vault opening is what lets the first session open.
                self.select_first_if_none(cx);
            }
        }
        cx.notify();
    }
}
