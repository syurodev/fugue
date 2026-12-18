//! The session store: the list of sessions grouped by workspace, the selection, the connection state and
//! the transcript model, plus the bridge that turns the hostlink's updates into changes of these. The
//! user's choices (select a session, retry) become link commands. Accounts also write: sign-in and its code.

use std::collections::HashSet;

use fugue_hostlink::{spawn, Command, Handle, LinkState, Update};
use gpui::prelude::*;
use gpui::{Context, Entity, SharedString, Task};
use tokio::sync::mpsc::Receiver;

use crate::accounts::AccountsStore;
use crate::age::now_secs;
use crate::sessions::{from_host, GroupVm};
use crate::transcript::Transcript;
use crate::vault::VaultStore;
use crate::vault_model::Gate;

pub struct SessionStore {
    /// Sessions grouped by workspace: the sample in demo mode, the host's list otherwise.
    groups: Vec<GroupVm>,
    selected: Option<SharedString>,
    /// Workspaces whose `Closed` fold the user opened.
    fold_open: HashSet<SharedString>,
    /// `None` in demo mode, where the app does not connect.
    host: Option<Handle>,
    link: LinkState,
    transcript: Entity<Transcript>,
    /// The Accounts module's store. The bridge below hands it the updates that are about accounts.
    accounts: Entity<AccountsStore>,
    /// The vault: its gate stands in front of every module while the vault is not unlocked.
    vault: Entity<VaultStore>,
    _bridge: Option<Task<()>>,
}

impl SessionStore {
    /// The demo: synthetic sessions and transcript, no connection (`FUGUE_DEMO=1`).
    pub fn demo(groups: Vec<GroupVm>, selected: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            groups,
            selected: Some(selected),
            fold_open: HashSet::new(),
            host: None,
            link: LinkState::Connecting,
            transcript: cx.new(Transcript::demo),
            accounts: cx.new(|_| AccountsStore::new(None)),
            vault: cx.new(|_| VaultStore::new(None)),
            _bridge: None,
        }
    }

    /// Starts the hostlink and follows it. If the link thread cannot start, the store shows `Disconnected`.
    pub fn connect(cx: &mut Context<Self>) -> Self {
        let started = spawn().map_err(|err| eprintln!("could not start the host link: {err}"));
        let (host, updates) = match started {
            Ok((handle, updates)) => (handle, Some(updates)),
            Err(()) => (Handle::closed(), None),
        };
        let transcript = cx.new(|cx| Transcript::live(host.clone(), cx));
        let accounts = cx.new(|_| AccountsStore::new(Some(host.clone())));
        let vault = cx.new(|_| VaultStore::new(Some(host.clone())));
        Self {
            groups: Vec::new(),
            selected: None,
            fold_open: HashSet::new(),
            link: if updates.is_some() { LinkState::Connecting } else { LinkState::Disconnected },
            _bridge: updates.map(|updates| Self::watch(updates, cx)),
            host: Some(host),
            transcript,
            accounts,
            vault,
        }
    }

    /// True when the store follows a real host (not the demo).
    pub fn is_live(&self) -> bool {
        self.host.is_some()
    }

    pub fn groups(&self) -> &[GroupVm] {
        &self.groups
    }

    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    pub fn fold_open(&self) -> &HashSet<SharedString> {
        &self.fold_open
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

    pub fn transcript(&self) -> &Entity<Transcript> {
        &self.transcript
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

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Link(state) => {
                if matches!(state, LinkState::NotRunning | LinkState::Untrusted(_) | LinkState::VersionMismatch { .. }) {
                    self.groups.clear();
                }
                let came_back = matches!(state, LinkState::Connected { .. }) && !matches!(self.link, LinkState::Connected { .. });
                self.link = state;
                if came_back {
                    // A host that restarted may have locked; the old answer no longer counts.
                    self.vault.update(cx, |v, cx| v.reconnected(cx));
                }
            }
            Update::Sessions { sessions, workspaces } => {
                self.groups = from_host(&sessions, &workspaces, now_secs());
                self.select_first_if_none(cx);
            }
            Update::Page { session_id, before_sequence, entries, has_more, took } => {
                self.transcript.update(cx, |t, cx| t.apply_page(&session_id, before_sequence, entries, has_more, took, cx));
            }
            Update::PageFailed { session_id } => self.transcript.update(cx, |t, cx| t.page_failed(&session_id, cx)),
            Update::Live { session_id, live } => self.transcript.update(cx, |t, cx| t.apply_live(&session_id, live, cx)),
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
        if self.selected.is_some() || self.vault_blocks(cx) {
            return;
        }
        let first = self.groups.iter().flat_map(|g| g.open.iter().chain(g.closed.iter())).next().map(|s| s.id.clone());
        if let Some(id) = first {
            self.select_session(id, cx);
        }
    }

    pub fn select_session(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.selected = Some(id.clone());
        if self.host.is_some() {
            self.transcript.update(cx, |t, cx| t.select(Some(id.to_string()), cx));
        }
        cx.notify();
    }

    pub fn toggle_fold(&mut self, group: &SharedString, cx: &mut Context<Self>) {
        if !self.fold_open.remove(group) {
            self.fold_open.insert(group.clone());
        }
        cx.notify();
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = &self.host {
            host.send(Command::Retry);
            self.link = LinkState::Connecting;
            cx.notify();
        }
    }
}
