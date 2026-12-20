//! The session store: the sidebar's session tree (state in `session_tree_model.rs`), the selection, the connection state and
//! the transcript model, plus the bridge that turns the hostlink's updates into changes of these. The
//! user's choices (select a session, retry) become link commands. Accounts also write: sign-in and its code.

use fugue_hostlink::{spawn, Command, FollowRefused, Handle, LinkState, SessionTree, Update, Workspace};
use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, Task};
use tokio::sync::mpsc::Receiver;

use crate::accounts::AccountsStore;
use crate::approvals::ApprovalsStore;
use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_model::Target;
use crate::layout::{LayoutStore, MAIN_WINDOW_ID};
use crate::preferences::PreferencesStore;
use crate::session_panes::Panes;
use crate::session_tree_model::{Read, TreeState};
use crate::session_tree_rows::Nav;
use crate::vault::VaultStore;
use crate::vault_model::Gate;
use crate::workspace_config::WorkspaceConfigStore;

/// The user opened a session from the tree (a click or Enter on its row). The store does not choose a slot for it: the
/// app places it in the grid (`beside` is a Cmd/Ctrl+click) and tells the store which sessions are shown.
pub struct SessionRowOpened {
    pub session_id: String,
    pub beside: bool,
}

impl EventEmitter<SessionRowOpened> for SessionStore {}

/// A draft started a session: the slot that drew the draft shows it now, and the keyboard follows it into its composer.
pub struct SessionStartedByDraft {
    pub session_id: String,
}

impl EventEmitter<SessionStartedByDraft> for SessionStore {}

pub struct SessionStore {
    /// The sidebar: workspaces with the host's session tree, the selection, folds, paging and the keyboard cursor.
    pub(crate) tree: TreeState,
    /// `None` in demo mode, where the app does not connect.
    pub(crate) host: Option<Handle>,
    pub(crate) link: LinkState,
    /// One transcript and composer per session the app shows (FUG-435).
    pub(crate) panes: Panes,
    /// The last set of sessions the link refused as too many; cleared by the next set that is taken.
    pub(crate) follow_refused: Option<FollowRefused>,
    /// Set once the first session was highlighted for the app to open on, so it happens once per window.
    pub(crate) first_selected: bool,
    /// The Accounts module's store. The bridge below hands it the updates that are about accounts.
    pub(crate) accounts: Entity<AccountsStore>,
    /// The new-session draft's composer (FUG-413): one per window, because a draft belongs to no session. Each
    /// session's own composer is in its pane.
    pub(crate) draft_composer: Entity<ComposerStore>,
    /// The pending approvals, drawn at the end of the open session's transcript (FUG-416).
    pub(crate) approvals: Entity<ApprovalsStore>,
    /// The workspace of the new-session draft shown in place of a session, when one is open.
    pub(crate) draft: Option<String>,
    /// The vault: its gate stands in front of every module while the vault is not unlocked.
    pub(crate) vault: Entity<VaultStore>,
    /// The settings screen's stores: the desktop preferences and a workspace's configuration (FUG-427). The
    /// preferences are read when the link connects (the theme applies at launch); the configuration, when a view asks.
    pub(crate) preferences: Entity<PreferencesStore>,
    /// The window's saved slot layout (FUG-436): read when the link connects, written back after the grid changes.
    pub(crate) layout: Entity<LayoutStore>,
    pub(crate) workspace_config: Entity<WorkspaceConfigStore>,
    pub(crate) _bridge: Option<Task<()>>,
    /// Reads the tree again every minute: the age in a status line is the host's clock at the time of the call.
    pub(crate) _age: Option<Task<()>>,
    /// The settle wait between two rounds, while one is running.
    pub(crate) _settle: Option<Task<()>>,
}

impl SessionStore {
    /// The demo: synthetic sessions and transcript, no connection (`FUGUE_DEMO=1`).
    pub fn demo(workspaces: Vec<(Workspace, SessionTree)>, selected: &str, cx: &mut Context<Self>) -> Self {
        let mut tree = TreeState::offline(workspaces);
        tree.select(selected);
        let draft_composer = cx.new(|_| ComposerStore::new(None));
        Self::follow_composer(&draft_composer, cx);
        Self {
            draft_composer,
            panes: Panes::demo(),
            follow_refused: None,
            first_selected: false,
            approvals: cx.new(|_| ApprovalsStore::new(None)),
            draft: None,
            tree,
            host: None,
            link: LinkState::Connecting,
            accounts: cx.new(|_| AccountsStore::new(None)),
            vault: cx.new(|_| VaultStore::new(None)),
            preferences: cx.new(|_| PreferencesStore::new(None)),
            layout: cx.new(|_| LayoutStore::new(MAIN_WINDOW_ID, None)),
            workspace_config: cx.new(|_| WorkspaceConfigStore::new(None)),
            _bridge: None,
            _age: None,
            _settle: None,
        }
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
        let layout = cx.new(|_| LayoutStore::new(MAIN_WINDOW_ID, Some(host.clone())));
        let workspace_config = cx.new(|_| WorkspaceConfigStore::new(Some(host.clone())));
        let draft_composer = cx.new(|_| ComposerStore::new(Some(host.clone())));
        let approvals = cx.new(|_| ApprovalsStore::new(Some(host.clone())));
        Self::follow_composer(&draft_composer, cx);
        Self {
            draft_composer,
            panes: Panes::live(host.clone()),
            follow_refused: None,
            first_selected: false,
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
            layout,
            workspace_config,
        }
    }

    /// A draft that started a session asks the store to open it.
    fn follow_composer(composer: &Entity<ComposerStore>, cx: &mut Context<Self>) {
        cx.subscribe(composer, |this, _, event: &ComposerEvent, cx| match event {
            ComposerEvent::Handoff(handoff) => this.panes.hand_off(handoff.clone(), cx),
            ComposerEvent::Open(id) => {
                this.draft = None;
                cx.emit(SessionStartedByDraft { session_id: id.clone() });
                cx.notify();
            }
            ComposerEvent::Clear { .. } | ComposerEvent::Restore { .. } => {}
        })
        .detach();
    }

    pub fn approvals(&self) -> &Entity<ApprovalsStore> {
        &self.approvals
    }

    pub fn preferences(&self) -> &Entity<PreferencesStore> {
        &self.preferences
    }

    pub fn layout(&self) -> &Entity<LayoutStore> {
        &self.layout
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

    /// True when a draft can be opened: some workspace is known to hold it.
    pub fn can_open_draft(&self) -> bool {
        self.draft_workspace().is_some()
    }

    /// The sidebar's New session: the draft of the workspace selected there.
    /// False when no workspace is known to hold it.
    pub fn open_draft(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(workspace) = self.draft_workspace() else { return false };
        self.draft = Some(workspace.clone());
        self.draft_composer.update(cx, |c, cx| c.want(Target::Draft(workspace), cx));
        cx.notify();
        true
    }

    /// The draft is not shown any more (its slot took a session or was closed).
    pub fn close_draft(&mut self, cx: &mut Context<Self>) {
        if self.draft.take().is_some() {
            cx.notify();
        }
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

    /// The layout is not saved yet, so the app opens on the first session of the first workspace, once: it is
    /// highlighted, and the app shows it in the Session slot. Not while the vault is in front: nothing behind the gate
    /// reads session content.
    pub(crate) fn select_first_if_none(&mut self, cx: &mut Context<Self>) {
        if self.first_selected || self.tree.selected().is_some() || self.vault_blocks(cx) {
            return;
        }
        if let Some(id) = self.tree.first_session() {
            self.first_selected = true;
            self.highlight(Some(&id), cx);
        }
    }

    /// The sidebar's highlight: the session of the active Session slot, or none when the active slot is not one. It
    /// shows nothing by itself (`show_sessions` does). Nothing happens when it is already so.
    pub fn highlight(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.tree.selected() == id {
            return;
        }
        match id {
            Some(id) => {
                let reads = self.tree.select(id);
                self.reads(reads, cx);
            }
            None => self.tree.clear_selection(),
        }
        cx.notify();
    }

    /// The sidebar filter's text. The host filters; the change is a read.
    pub fn set_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        let reads = self.tree.set_query(text);
        self.reads(reads, cx);
        cx.notify();
    }

    /// Quick Open picked a workspace: it is unfolded in the sidebar and the keyboard cursor stands on it.
    pub fn reveal_workspace(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        if self.tree.reveal_workspace(workspace_id) {
            cx.notify();
        }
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
        self.opened(open, false, reads, cx);
    }

    /// A click on a row: the cursor goes there and the row acts (a session opens, a section folds). `beside` is a
    /// Cmd/Ctrl+click: the session opens next to the active slot.
    pub fn tree_activate(&mut self, key: &str, beside: bool, cx: &mut Context<Self>) {
        let (open, reads) = self.tree.activate(key);
        self.opened(open, beside, reads, cx);
    }

    /// A click on a row's chevron.
    pub fn tree_toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        let reads = self.tree.toggle_key(key);
        self.reads(reads, cx);
        cx.notify();
    }

    fn opened(&mut self, open: Option<String>, beside: bool, reads: Vec<Read>, cx: &mut Context<Self>) {
        self.reads(reads, cx);
        match open {
            Some(session_id) => cx.emit(SessionRowOpened { session_id, beside }),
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
