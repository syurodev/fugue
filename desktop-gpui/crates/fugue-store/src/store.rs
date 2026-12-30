//! The session store: the sidebar's session tree (state in `session_tree_model.rs`), the selection, the connection state and
//! the transcript model, plus the bridge that turns the hostlink's updates into changes of these. The
//! user's choices (select a session, retry) become link commands. Accounts also write: sign-in and its code.

use crate::env::env_flag;
use std::collections::HashMap;

use fugue_hostlink::CodeUpdate;
use fugue_hostlink::{spawn, Command, FollowRefused, Handle, LinkState, SessionPulls, SessionTree, Update, Workspace};
use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, Task};
use tokio::sync::mpsc::Receiver;

use crate::accounts::AccountsStore;
use crate::approvals::ApprovalsStore;
use crate::composer::ComposerStore;
use crate::composer_model::Handoff;
use crate::layout::LayoutStore;
use crate::preferences::PreferencesStore;
use crate::pulls_model::PullsState;
use crate::session_panes::Panes;
use crate::session_tree_listing::FIRST_WAIT;
use crate::session_tree_model::{Read, TreeState};
use crate::session_tree_rows::Nav;
use crate::shown_union::{ShownUnion, WindowKey};
use crate::vault::VaultStore;
use crate::vault_model::Gate;
use crate::workspace_config::WorkspaceConfigStore;

/// The user opened a session from a window's tree (a click or Enter on its row). Nothing chooses a slot for it here: the
/// window's frame places it in its grid (`beside` is a Cmd/Ctrl+click) and tells the store which sessions it shows. Emitted
/// by the window's `WindowState`.
pub struct SessionRowOpened {
    pub session_id: String,
    pub beside: bool,
}

/// The user pressed New session on a workspace's row. Emitted by the window's `WindowState`.
pub struct NewSessionAsked {
    pub workspace_id: String,
}

/// A window's draft started a session: the slot that drew the draft shows it now, and the keyboard follows it into its
/// composer. Emitted by the window's `WindowState`.
pub struct SessionStartedByDraft {
    pub session_id: String,
    /// The host took the first prompt as well: the composer may move on. False when the send failed and the text is kept.
    pub accepted: bool,
}

/// Shown sessions the host no longer lists (deleted or archived): every window clears them from its grid.
pub struct SessionsGone {
    pub session_ids: Vec<String>,
}

impl EventEmitter<SessionsGone> for SessionStore {}
impl EventEmitter<CodeUpdate> for SessionStore {}

/// The app-wide store: the link, the vault gate, the session tree, the panes of the followed sessions, preferences, accounts and
/// approvals. What belongs to one window (its layout, draft and highlight) is in `WindowState`.
pub struct SessionStore {
    /// The sidebar: workspaces with the host's session tree, the selection, folds, paging and the keyboard cursor.
    pub(crate) tree: TreeState,
    /// The open pull request card (FUG-685).
    pub(crate) pulls: PullsState,
    /// `None` in demo mode, where the app does not connect.
    pub(crate) host: Option<Handle>,
    pub(crate) link: LinkState,
    /// One transcript and composer per session the app shows (FUG-435).
    pub(crate) panes: Panes,
    /// The sessions each window shows; the link follows their union (`shown_union.rs`).
    pub(crate) shown: ShownUnion,
    /// Each window's last set refused as too many; cleared by the next set that window has taken.
    pub(crate) refused: Vec<(WindowKey, FollowRefused)>,
    /// A refusal that came from the link thread: it is for no window in particular, so every window says it.
    pub(crate) link_refused: Option<FollowRefused>,
    /// The saved layout and draft composer of each open window, to route the host's answers to them. A window leaves it when it
    /// is released, so a window that takes the same id later is the only one that gets that record's answers.
    pub(crate) layouts: Vec<(WindowKey, Entity<LayoutStore>)>,
    pub(crate) drafts: Vec<(WindowKey, Entity<ComposerStore>)>,
    /// Set once the first session was highlighted for the app to open on, so it happens once per app.
    pub(crate) first_selected: bool,
    /// The Accounts module's store. The bridge below hands it the updates that are about accounts.
    pub(crate) accounts: Entity<AccountsStore>,
    /// The pending approvals, drawn at the end of the open session's transcript (FUG-416).
    pub(crate) approvals: Entity<ApprovalsStore>,
    /// The vault: its gate stands in front of every module while the vault is not unlocked.
    pub(crate) vault: Entity<VaultStore>,
    /// The vault was seen locked: what was read behind it has no title and no branch.
    pub(crate) tree_behind_lock: bool,
    /// The settings screen's stores: the desktop preferences and a workspace's configuration (FUG-427). The
    /// preferences are read when the link connects (the theme applies at launch); the configuration, when a view asks.
    pub(crate) preferences: Entity<PreferencesStore>,
    pub(crate) workspace_config: Entity<WorkspaceConfigStore>,
    pub(crate) _bridge: Option<Task<()>>,
    /// Reads the tree again every minute: the age in a status line is the host's clock at the time of the call.
    pub(crate) _age: Option<Task<()>>,
    /// The settle wait between two rounds, while one is running.
    pub(crate) _settle: Option<Task<()>>,
    /// The same for Quick Open's search.
    pub(crate) _search_settle: Option<Task<()>>,
    /// Ends the wait for a workspace that does not answer, before the first session is chosen.
    pub(crate) _first_wait: Option<Task<()>>,
    pub(crate) view_timers: crate::sidebar_view_store::ViewTimers,
}

impl SessionStore {
    /// The demo: synthetic sessions and transcript, no connection (`FUGUE_DEMO=1`).
    pub fn demo(workspaces: Vec<(Workspace, SessionTree)>, selected: &str, cx: &mut Context<Self>) -> Self {
        let mut tree = TreeState::offline(workspaces);
        tree.select(selected);
        let mut this = Self {
            panes: Panes::demo(),
            shown: ShownUnion::default(),
            refused: Vec::new(),
            link_refused: None,
            layouts: Vec::new(),
            drafts: Vec::new(),
            first_selected: false,
            approvals: cx.new(|_| ApprovalsStore::new(None)),
            tree,
            pulls: PullsState::demo(HashMap::new()),
            host: None,
            link: LinkState::Connecting,
            accounts: cx.new(|_| AccountsStore::demo()),
            vault: cx.new(|_| VaultStore::new(None)),
            tree_behind_lock: false,
            preferences: cx.new(|_| PreferencesStore::new(None)),
            workspace_config: cx.new(|_| WorkspaceConfigStore::new(None)),
            _bridge: None,
            _age: None,
            _settle: None,
            _search_settle: None,
            _first_wait: None,
            view_timers: Default::default(),
        };
        if env_flag("FUGUE_DEMO_MOTION", false) {
            this.demo_motion(selected, cx);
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
        let approvals = cx.new(|_| ApprovalsStore::new(Some(host.clone())));
        Self {
            panes: Panes::live(host.clone()),
            shown: ShownUnion::default(),
            refused: Vec::new(),
            link_refused: None,
            layouts: Vec::new(),
            drafts: Vec::new(),
            first_selected: false,
            approvals,
            tree: TreeState::default(),
            pulls: PullsState::default(),
            link: if updates.is_some() { LinkState::Connecting } else { LinkState::Disconnected },
            _age: updates.is_some().then(|| Self::age_timer(cx)),
            _bridge: updates.map(|updates| Self::watch(updates, cx)),
            _settle: None,
            _search_settle: None,
            _first_wait: None,
            view_timers: Default::default(),
            host: Some(host),
            accounts,
            vault,
            tree_behind_lock: false,
            preferences,
            workspace_config,
        }
    }

    pub fn approvals(&self) -> &Entity<ApprovalsStore> {
        &self.approvals
    }

    pub fn preferences(&self) -> &Entity<PreferencesStore> {
        &self.preferences
    }

    /// The layout the Settings window saves its pane choice with: the one of the open window with the lowest pool id.
    pub fn settings_layout(&self, cx: &gpui::App) -> Option<Entity<LayoutStore>> {
        let open = self.layouts.iter().map(|(_, layout)| layout);
        open.min_by_key(|layout| crate::window_pool::pool_index(layout.read(cx).window_id()).unwrap_or(usize::MAX)).cloned()
    }

    /// A window opened: its layout and draft composer get the host's answers meant for them.
    pub(crate) fn register_window(&mut self, window: WindowKey, layout: &Entity<LayoutStore>, draft: &Entity<ComposerStore>) {
        self.layouts.push((window, layout.clone()));
        self.drafts.push((window, draft.clone()));
    }

    pub(crate) fn live_layouts(&self) -> Vec<Entity<LayoutStore>> {
        self.layouts.iter().map(|(_, layout)| layout.clone()).collect()
    }

    pub(crate) fn live_drafts(&self) -> Vec<Entity<ComposerStore>> {
        self.drafts.iter().map(|(_, draft)| draft.clone()).collect()
    }

    /// A draft's first send failed after its session started: the session's composer takes over, now or when its pane exists.
    pub(crate) fn hand_off(&mut self, handoff: Handoff, cx: &mut Context<Self>) {
        self.panes.hand_off(handoff, cx);
    }

    /// A window's highlight moved from `before` to `now`. The tree keeps one selection for its reads (pinning a closed
    /// session, the first-session shortcut): the latest highlight, and it is cleared only by the window that set it.
    pub(crate) fn window_highlighted(&mut self, before: Option<&str>, now: Option<&str>, cx: &mut Context<Self>) {
        match now {
            Some(id) => self.highlight(Some(id), cx),
            None if before.is_some() && self.tree.selected() == before => self.highlight(None, cx),
            None => {}
        }
    }

    pub fn workspace_config(&self) -> &Entity<WorkspaceConfigStore> {
        &self.workspace_config
    }

    /// True when the store follows a real host (not the demo).
    pub fn is_live(&self) -> bool {
        self.host.is_some()
    }

    pub fn pulls(&self) -> &PullsState {
        &self.pulls
    }

    /// The demo's pull requests, by session.
    pub fn set_demo_pulls(&mut self, answers: HashMap<String, SessionPulls>) {
        self.pulls = PullsState::demo(answers);
    }

    /// A session's card is opening: what the host holds is asked for, and old states are read again.
    pub fn open_pulls(&mut self, window: WindowKey, session_id: &str, cx: &mut Context<Self>) {
        let command = self.pulls.open(window, session_id);
        self.send_tree(command);
        cx.notify();
    }

    pub fn close_pulls(&mut self, window: WindowKey) {
        self.pulls.close(window);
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

    /// Once the workspaces are known, the first session is chosen after `FIRST_WAIT` at the latest.
    pub(crate) fn limit_first_wait(&mut self, cx: &mut Context<Self>) {
        if self.first_selected || self._first_wait.is_some() || !self.tree.listed() {
            return;
        }
        self._first_wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_WAIT).await;
            this.update(cx, |store, cx| {
                store.tree.stop_waiting();
                store.select_first_if_none(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Quick Open's text, empty when it closes: the host is asked for the sessions that are not listed.
    pub fn quick_search(&mut self, text: &str, cx: &mut Context<Self>) {
        let reads = self.tree.set_search(text);
        self.send_reads(reads);
        cx.notify();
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
    /// Returns the session that opened, for the window whose tree it is to place.
    pub fn tree_activate_cursor(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let (open, reads) = self.tree.activate_cursor();
        self.opened(open, reads, cx)
    }

    /// A click on a row: the cursor goes there and the row acts (a session opens, a section folds). Returns the session that
    /// opened, for the window whose tree it is to place (beside the active slot on a Cmd/Ctrl+click).
    pub fn tree_activate(&mut self, key: &str, cx: &mut Context<Self>) -> Option<String> {
        let (open, reads) = self.tree.activate(key);
        self.opened(open, reads, cx)
    }

    /// Reads the workspace list again after a failed first read.
    pub fn tree_retry(&mut self, cx: &mut Context<Self>) {
        let reads = self.tree.retry_list();
        self.send_reads(reads);
        cx.notify();
    }

    /// A click on a row's chevron.
    pub fn tree_toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        self.tree.toggle_key(key);
        cx.notify();
    }

    fn opened(&mut self, open: Option<String>, reads: Vec<Read>, cx: &mut Context<Self>) -> Option<String> {
        self.reads(reads, cx);
        cx.notify();
        open
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        // A link that is up ignores a retry: saying "connecting" here would leave the screen there for good.
        if matches!(self.link, LinkState::Connected { .. }) {
            return;
        }
        if let Some(host) = &self.host {
            host.send(Command::Retry);
            self.link = LinkState::Connecting;
            cx.notify();
        }
    }
}
