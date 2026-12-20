//! The session store: the sidebar's session tree (state in `session_tree_model.rs`), the selection, the connection state and
//! the transcript model, plus the bridge that turns the hostlink's updates into changes of these. The
//! user's choices (select a session, retry) become link commands. Accounts also write: sign-in and its code.

use std::time::Duration;

use fugue_hostlink::{spawn, Command, FollowRefused, Handle, LinkState, SessionTree, TreeCommand, TreeUpdate, Update, Workspace};
use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, SharedString, Task};
use tokio::sync::mpsc::Receiver;

use crate::accounts::AccountsStore;
use crate::approvals::ApprovalsStore;
use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_model::Target;
use crate::preferences::PreferencesStore;
use crate::session_panes::{Panes, SessionPane};
use crate::session_tree_model::{Read, Signal, TreeState, SETTLE};
use crate::session_tree_rows::Nav;
use crate::transcript::Transcript;
use crate::vault::VaultStore;
use crate::vault_model::Gate;
use crate::workspace_config::WorkspaceConfigStore;

/// The user opened a session from the tree (a click or Enter on its row), as opposed to the store choosing one by itself.
pub struct SessionRowOpened;

impl EventEmitter<SessionRowOpened> for SessionStore {}

pub struct SessionStore {
    /// The sidebar: workspaces with the host's session tree, the selection, folds, paging and the keyboard cursor.
    tree: TreeState,
    /// `None` in demo mode, where the app does not connect.
    host: Option<Handle>,
    link: LinkState,
    /// One transcript and composer per session the app shows (FUG-435).
    pub(crate) panes: Panes,
    /// The last set of sessions the link refused as too many; cleared by the next set that is taken.
    pub(crate) follow_refused: Option<FollowRefused>,
    /// The Accounts module's store. The bridge below hands it the updates that are about accounts.
    accounts: Entity<AccountsStore>,
    /// The new-session draft's composer (FUG-413): one per window, because a draft belongs to no session. Each
    /// session's own composer is in its pane.
    pub(crate) draft_composer: Entity<ComposerStore>,
    /// The pending approvals, drawn at the end of the open session's transcript (FUG-416).
    approvals: Entity<ApprovalsStore>,
    /// The workspace of the new-session draft shown in place of a session, when one is open.
    draft: Option<String>,
    /// The vault: its gate stands in front of every module while the vault is not unlocked.
    vault: Entity<VaultStore>,
    /// The settings screen's stores: the desktop preferences and a workspace's configuration (FUG-427). They read
    /// nothing until a view asks.
    preferences: Entity<PreferencesStore>,
    workspace_config: Entity<WorkspaceConfigStore>,
    _bridge: Option<Task<()>>,
    /// Reads the tree again every minute: the age in a status line is the host's clock at the time of the call.
    _age: Option<Task<()>>,
    /// The settle wait between two rounds, while one is running.
    _settle: Option<Task<()>>,
}

const AGE_REFRESH: Duration = Duration::from_secs(60);

impl SessionStore {
    /// The demo: synthetic sessions and transcript, no connection (`FUGUE_DEMO=1`).
    pub fn demo(workspaces: Vec<(Workspace, SessionTree)>, selected: &str, cx: &mut Context<Self>) -> Self {
        let mut tree = TreeState::offline(workspaces);
        tree.select(selected);
        let draft_composer = cx.new(|_| ComposerStore::new(None));
        Self::follow_composer(&draft_composer, cx);
        let demo = SessionPane { transcript: cx.new(Transcript::demo), composer: cx.new(|_| ComposerStore::new(None)) };
        let mut this = Self {
            draft_composer,
            panes: Panes::demo(demo),
            follow_refused: None,
            approvals: cx.new(|_| ApprovalsStore::new(None)),
            draft: None,
            tree,
            host: None,
            link: LinkState::Connecting,
            accounts: cx.new(|_| AccountsStore::new(None)),
            vault: cx.new(|_| VaultStore::new(None)),
            preferences: cx.new(|_| PreferencesStore::new(None)),
            workspace_config: cx.new(|_| WorkspaceConfigStore::new(None)),
            _bridge: None,
            _age: None,
            _settle: None,
        };
        if !selected.is_empty() {
            this.show_sessions(&[selected.to_owned()], cx);
        }
        this
    }

    /// Starts the hostlink and follows it. If the link thread cannot start, the store shows `Disconnected`.
    pub fn connect(cx: &mut Context<Self>) -> Self {
        let started = spawn().map_err(|err| eprintln!("could not start the host link: {err}"));
        match started {
            Ok((handle, updates)) => Self::linked(handle, Some(updates), cx),
            Err(()) => Self::linked(Handle::closed(), None, cx),
        }
    }

    /// A store over a link: `updates` is what the link thread tells, `None` when it never started.
    pub(crate) fn linked(host: Handle, updates: Option<Receiver<Update>>, cx: &mut Context<Self>) -> Self {
        let accounts = cx.new(|_| AccountsStore::new(Some(host.clone())));
        let vault = cx.new(|_| VaultStore::new(Some(host.clone())));
        let preferences = cx.new(|_| PreferencesStore::new(Some(host.clone())));
        let workspace_config = cx.new(|_| WorkspaceConfigStore::new(Some(host.clone())));
        let draft_composer = cx.new(|_| ComposerStore::new(Some(host.clone())));
        let approvals = cx.new(|_| ApprovalsStore::new(Some(host.clone())));
        Self::follow_composer(&draft_composer, cx);
        Self {
            draft_composer,
            panes: Panes::live(host.clone()),
            follow_refused: None,
            approvals,
            draft: None,
            tree: TreeState::default(),
            link: if updates.is_some() { LinkState::Connecting } else { LinkState::Disconnected },
            _age: updates.is_some().then(|| Self::age_timer(cx)),
            _bridge: updates.map(|updates| Self::watch(updates, cx)),
            _settle: None,
            host: Some(host),
            accounts,
            vault,
            preferences,
            workspace_config,
        }
    }

    /// A draft that started a session asks the store to open it.
    fn follow_composer(composer: &Entity<ComposerStore>, cx: &mut Context<Self>) {
        cx.subscribe(composer, |this, _, event: &ComposerEvent, cx| match event {
            ComposerEvent::Handoff(handoff) => this.panes.hand_off(handoff.clone(), cx),
            ComposerEvent::Open(id) => this.select_session(id.clone().into(), cx),
            ComposerEvent::Clear { .. } => {}
        })
        .detach();
    }

    pub fn approvals(&self) -> &Entity<ApprovalsStore> {
        &self.approvals
    }

    pub fn preferences(&self) -> &Entity<PreferencesStore> {
        &self.preferences
    }

    pub fn workspace_config(&self) -> &Entity<WorkspaceConfigStore> {
        &self.workspace_config
    }

    /// The workspace of the open draft: a new session is shown in place of the transcript.
    pub fn draft(&self) -> Option<&str> {
        self.draft.as_deref()
    }

    /// The workspace selected in the sidebar: the open session's, else the first one with an id.
    fn draft_workspace(&self) -> Option<String> {
        let tree = &self.tree;
        let own = self.selected().and_then(|id| tree.find_session(id)).map(|(ws, _)| ws);
        own.filter(|ws| !ws.id.is_empty()).or_else(|| tree.workspaces().iter().find(|ws| !ws.id.is_empty())).map(|ws| ws.id.clone())
    }

    /// The sidebar's New session: the draft of the workspace selected there.
    pub fn open_draft(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.draft_workspace() else { return };
        self.draft = Some(workspace.clone());
        self.draft_composer.update(cx, |c, cx| c.want(Target::Draft(workspace), cx));
        cx.notify();
    }

    /// True when the store follows a real host (not the demo).
    pub fn is_live(&self) -> bool {
        self.host.is_some()
    }

    pub fn tree(&self) -> &TreeState {
        &self.tree
    }

    pub fn selected(&self) -> Option<&str> {
        self.tree.selected()
    }

    pub fn link(&self) -> &LinkState {
        &self.link
    }

    pub fn accounts(&self) -> &Entity<AccountsStore> {
        &self.accounts
    }

    pub fn vault(&self) -> &Entity<VaultStore> {
        &self.vault
    }

    /// True while the vault stands in front of the app: nothing behind it may read session content or
    /// open a module. Always false in the demo, which has no vault.
    pub fn vault_blocks(&self, cx: &gpui::App) -> bool {
        self.vault.read(cx).gate() != Gate::Open
    }

    /// Applies the link's updates on the UI thread, for as long as the link lives.
    fn watch(mut updates: Receiver<Update>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                if this.update(cx, |store, cx| store.apply(update, cx)).is_err() {
                    return;
                }
            }
        })
    }

    fn age_timer(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGE_REFRESH).await;
            if this.update(cx, |store, cx| store.read_again(cx)).is_err() {
                return;
            }
        })
    }

    /// Sends the reads a transition asked for. With no host (the demo) there are none.
    fn send_reads(&self, reads: Vec<Read>) {
        let Some(host) = &self.host else { return };
        for read in reads {
            let command = match read {
                Read::Workspaces => TreeCommand::Workspaces,
                Read::Tree(request) => TreeCommand::Tree(request),
            };
            host.send(Command::SessionTree(command));
        }
    }

    /// The age timer: the trees are read again, the workspace list is not.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        let reads = self.tree.signal(Signal::Trees);
        self.reads(reads, cx);
    }

    /// Sends reads, and starts the settle wait when the tree asks for one: a round that ended with signals
    /// waiting does not start the next one until `SETTLE` has passed.
    fn reads(&mut self, reads: Vec<Read>, cx: &mut Context<Self>) {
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
                }
                let came_back = matches!(state, LinkState::Connected { .. }) && !matches!(self.link, LinkState::Connected { .. });
                self.link = state;
                if came_back {
                    // A host that restarted may have locked; the old answer no longer counts.
                    self.vault.update(cx, |v, cx| v.reconnected(cx));
                    self.draft_composer.update(cx, |c, cx| c.reconnected(cx));
                    self.panes.reconnected(cx);
                    self.approvals.update(cx, |a, cx| a.reconnected(cx));
                    self.preferences.update(cx, |p, cx| p.reconnected(cx));
                    self.workspace_config.update(cx, |w, cx| w.reconnected(cx));
                    self.tree.reconnected();
                }
            }
            Update::Tree(update) => {
                if let TreeUpdate::Signal { workspaces, interaction } = &update {
                    if *interaction {
                        self.approvals.update(cx, |a, cx| a.signal(cx));
                    }
                    // The same topics say the open session's state moved, and a draft's workspace may have changed.
                    let workspaces = *workspaces;
                    self.panes.signal(cx);
                    self.draft_composer.update(cx, |c, cx| {
                        c.signal(cx);
                        if workspaces {
                            c.workspaces_changed(cx);
                        }
                    });
                }
                let reads = match update {
                    TreeUpdate::Signal { workspaces, .. } => self.tree.signal(if workspaces { Signal::Workspaces } else { Signal::Trees }),
                    TreeUpdate::Workspaces { seq, result } => self.tree.on_workspaces(seq, result),
                    TreeUpdate::Tree { seq, workspace_id, result } => self.tree.on_tree(seq, &workspace_id, result.map(|t| *t)),
                };
                self.reads(reads, cx);
                self.select_first_if_none(cx);
            }
            Update::Rows(update) => self.panes.rows(update, cx),
            Update::Live { session_id, live } => self.panes.live_change(&session_id, live, cx),
            Update::Composer(update) => {
                if let Some(draft) = self.panes.composer(update, cx) {
                    self.draft_composer.update(cx, |c, cx| c.apply(draft, cx));
                }
            }
            Update::FollowRefused(refused) => self.follow_refused = Some(refused),
            Update::Approvals(update) => self.approvals.update(cx, |a, cx| a.apply(update, cx)),
            Update::Preferences(update) => self.preferences.update(cx, |p, cx| p.apply(update, cx)),
            Update::WorkspaceConfig(update) => self.workspace_config.update(cx, |w, cx| w.apply(update, cx)),
            Update::Accounts(update) => self.accounts.update(cx, |a, cx| a.apply(update, cx)),
            Update::Vault(update) => {
                self.vault.update(cx, |v, cx| v.apply(update, cx));
                // The vault opening is what lets the first session open.
                self.select_first_if_none(cx);
            }
        }
        cx.notify();
    }

    /// The layout is not saved yet, so the app opens on the first session of the first workspace. Not while the
    /// vault is in front: selecting reads the transcript, and nothing behind the gate reads session content.
    fn select_first_if_none(&mut self, cx: &mut Context<Self>) {
        if self.tree.selected().is_some() || self.vault_blocks(cx) {
            return;
        }
        if let Some(id) = self.tree.first_session() {
            self.select_session(id.into(), cx);
        }
    }

    pub fn select_session(&mut self, id: SharedString, cx: &mut Context<Self>) {
        let reads = self.tree.select(&id);
        self.reads(reads, cx);
        self.draft = None;
        // The sidebar's selection is the session of the active Session slot: one session is shown.
        self.show_sessions(&[id.to_string()], cx);
    }

    /// The sidebar filter's text. The host filters; the change is a read.
    pub fn set_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        let reads = self.tree.set_query(text);
        self.reads(reads, cx);
        cx.notify();
    }

    /// An arrow key in the sidebar.
    pub fn tree_navigate(&mut self, nav: Nav, cx: &mut Context<Self>) {
        let reads = self.tree.navigate(nav);
        self.reads(reads, cx);
        cx.notify();
    }

    /// Enter on the cursor row.
    pub fn tree_activate_cursor(&mut self, cx: &mut Context<Self>) {
        let (open, reads) = self.tree.activate_cursor();
        self.opened(open, reads, cx);
    }

    /// A click on a row: the cursor goes there and the row acts (a session opens, a section folds).
    pub fn tree_activate(&mut self, key: &str, cx: &mut Context<Self>) {
        let (open, reads) = self.tree.activate(key);
        self.opened(open, reads, cx);
    }

    /// A click on a row's chevron.
    pub fn tree_toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        let reads = self.tree.toggle_key(key);
        self.reads(reads, cx);
        cx.notify();
    }

    fn opened(&mut self, open: Option<String>, reads: Vec<Read>, cx: &mut Context<Self>) {
        self.reads(reads, cx);
        match open {
            Some(id) => {
                self.select_session(id.into(), cx);
                cx.emit(SessionRowOpened);
            }
            None => cx.notify(),
        }
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = &self.host {
            host.send(Command::Retry);
            self.link = LinkState::Connecting;
            cx.notify();
        }
    }
}
