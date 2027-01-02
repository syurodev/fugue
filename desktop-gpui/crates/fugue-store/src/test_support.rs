//! What the app's tests tell a store that gates like a live one: no link thread stands behind it, so its commands go
//! nowhere and only these calls move the vault and the link. `fugue-app` may not depend on `fugue-hostlink`, which
//! is why the reports are made here. Compiled only with the `test-support` feature.

use std::sync::atomic::{AtomicU64, Ordering};

use fugue_hostlink::{Command, Handle, LinkState, TreeUpdate, Update, VaultCommand, VaultStatus, VaultUpdate, Workspace};
use gpui::Context;

use crate::store::SessionStore;
use crate::vault::VaultStore;

impl SessionStore {
    /// A store that follows a host, so the vault gates it. Its vault is not read yet and its link is down.
    pub fn unconnected(cx: &mut Context<Self>) -> Self {
        Self::linked(Handle::closed(), None, cx)
    }

    /// Puts a vault in front of a demo store, which keeps its rows: from here the store follows a host.
    pub fn gate_demo(&mut self, cx: &mut Context<Self>) {
        self.host = Some(Handle::closed());
        self.vault.update(cx, |vault, cx| {
            *vault = VaultStore::new(Some(Handle::closed()));
            cx.notify();
        });
    }

    /// `gate_demo` with a vault whose commands are kept, so that a test can ask whether the secrets were read.
    pub fn gate_demo_counting(&mut self, cx: &mut Context<Self>) -> SecretReads {
        self.gate_demo(cx);
        let (handle, commands) = Handle::watched();
        self.vault.update(cx, |vault, cx| {
            *vault = VaultStore::new(Some(handle));
            cx.notify();
        });
        SecretReads(commands)
    }

    /// The link moved, as the link thread reports it.
    pub fn report_link(&mut self, link: LinkState, cx: &mut Context<Self>) {
        self.apply(Update::Link(link), cx);
    }

    /// The host's answer to a read of the workspace list.
    pub fn report_workspaces(&mut self, workspaces: Vec<Workspace>, cx: &mut Context<Self>) {
        // Over what a demo store starts from, and newer with each answer.
        static SEQ: AtomicU64 = AtomicU64::new(1 << 32);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        self.apply(Update::Tree(TreeUpdate::Workspaces { seq, result: Ok(workspaces) }), cx);
    }

    /// Another read of the vault status that found it as it was: the same revision.
    pub fn report_vault_again(&mut self, state: &str, cx: &mut Context<Self>) {
        let (incarnation, revision) = self.vault.read(cx).state().epoch();
        let status = VaultStatus { state: state.into(), incarnation, revision, ..Default::default() };
        self.apply(Update::Vault(VaultUpdate::Status { seq: next_vault_seq(), result: Ok(status) }), cx);
    }

    /// An answer that says which run of the vault it is of, and which of its states.
    pub fn report_vault_of(&mut self, state: &str, incarnation: &str, revision: u64, cx: &mut Context<Self>) {
        let status = VaultStatus { state: state.into(), incarnation: incarnation.into(), revision, ..Default::default() };
        self.apply(Update::Vault(VaultUpdate::Status { seq: next_vault_seq(), result: Ok(status) }), cx);
    }

    /// The answer to a read of the vault status: `locked`, `unlocked`, `not_configured`, or a word the app does not
    /// know.
    pub fn report_vault(&mut self, state: &str, cx: &mut Context<Self>) {
        // Each answer is newer than the last, or the store drops it; the host's revision rises with it.
        let seq = next_vault_seq();
        let status = VaultStatus { state: state.into(), revision: seq, ..Default::default() };
        self.apply(Update::Vault(VaultUpdate::Status { seq, result: Ok(status) }), cx);
    }
}

/// The reads of the secret list that were asked for.
pub struct SecretReads(tokio::sync::mpsc::UnboundedReceiver<Command>);

impl SecretReads {
    /// How many since the last call.
    pub fn take(&mut self) -> usize {
        std::iter::from_fn(|| self.0.try_recv().ok()).filter(|command| matches!(command, Command::Vault(VaultCommand::Secrets))).count()
    }
}

fn next_vault_seq() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

impl crate::composer::ComposerStore {
    /// The host's facts about the open session: where it sits and whether a turn runs.
    pub fn sits(&mut self, workspace_id: &str, root_name: &str, state: &str) {
        let mut host = fugue_hostlink::SessionComposer::default();
        host.session.workspace_id = workspace_id.to_owned();
        host.session.root_name = root_name.to_owned();
        host.session.state = state.to_owned();
        self.state.host = Some(host);
    }

    /// The session's facts are not read yet.
    pub fn unread(&mut self) {
        self.state.host = None;
    }

    /// The vendor runs a turn of its own in the session the host has said to be at rest.
    pub fn runs_on_its_own(&mut self) {
        if let Some(host) = &mut self.state.host {
            host.session.own_turn = true;
        }
    }
}
