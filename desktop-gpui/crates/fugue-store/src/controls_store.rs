//! The composer store's side of the session controls (FUG-581): it keeps `Controls` in step with the shown session,
//! sends its commands, and takes the answers. With no host the demo answers. A continuation of `composer.rs`.

use fugue_hostlink::{CallbackUrl, Command, ControlsCommand, ControlsUpdate, VendorKind};
use gpui::Context;

use crate::composer::ComposerStore;
use crate::composer_model::Target;
use crate::controls_model::{quota_heavy, Controls};
use crate::session_panes::Panes;
use crate::store::SessionStore;

/// The multi-run commands of a draft, whose state the host does not send: the host's list for Antigravity
/// (`vendor.MultiAgentCommands`), as the Electron composer keeps it.
pub(crate) const DRAFT_MULTI_AGENT: [&str; 3] = ["swarm", "teamwork", "run-workflow"];

impl ComposerStore {
    pub fn controls(&self) -> &Controls {
        &self.controls
    }

    pub(crate) fn observe_controls(&mut self) {
        match self.state.target() {
            Target::Session(id) => self.controls.observe(id, self.state.info()),
            // A draft has no session's controls, but a locked vault stays locked.
            _ => {
                let locked = self.controls.locked();
                self.controls = Controls::default();
                self.controls.vault(locked);
            }
        }
    }

    /// True when the warning for a command that runs several model calls belongs on this prompt.
    pub fn quota_heavy(&self, prompt: &str) -> bool {
        match self.state.target() {
            Target::Session(_) => self.state.host().is_some_and(|h| quota_heavy(prompt, &h.multi_agent_commands)),
            Target::Draft(_) => {
                let agy = self.state.draft().is_some_and(|d| d.choice.vendor == Some(VendorKind::Agy));
                agy && quota_heavy(prompt, &DRAFT_MULTI_AGENT)
            }
            Target::None => false,
        }
    }

    /// The view draws the composer: read what it shows and does not have yet.
    pub fn ensure_controls(&mut self, cx: &mut Context<Self>) {
        let commands = self.controls.ensure();
        self.send_controls(commands, cx);
    }

    /// The user opened or refreshed the context panel, or a compaction finished: a read in flight is followed by another.
    pub fn refresh_context_usage(&mut self, cx: &mut Context<Self>) {
        let commands = self.controls.refresh_usage();
        self.send_controls(commands, cx);
    }

    /// The user opened or refreshed the MCP panel.
    pub fn refresh_mcp(&mut self, cx: &mut Context<Self>) {
        let commands = self.controls.refresh_mcp();
        self.send_controls(commands, cx);
    }

    pub fn mcp_reconnect(&mut self, server: &str, cx: &mut Context<Self>) {
        let command = self.controls.reconnect(server, command_id());
        self.send_controls(command.into_iter().collect(), cx);
    }

    pub fn mcp_toggle(&mut self, server: &str, enabled: bool, cx: &mut Context<Self>) {
        let command = self.controls.toggle(server, enabled, command_id());
        self.send_controls(command.into_iter().collect(), cx);
    }

    pub fn mcp_sign_in(&mut self, server: &str, cx: &mut Context<Self>) {
        let command = self.controls.authenticate(server, command_id());
        self.send_controls(command.into_iter().collect(), cx);
    }

    /// Takes the pasted address; it is kept only until the call ends.
    pub fn mcp_submit_callback(&mut self, pasted: String, cx: &mut Context<Self>) {
        let command = self.controls.submit_callback(CallbackUrl::new(pasted), command_id());
        self.send_controls(command.into_iter().collect(), cx);
    }

    pub fn mcp_leave_sign_in(&mut self, cx: &mut Context<Self>) {
        let commands = self.controls.leave_sign_in();
        self.send_controls(commands, cx);
    }

    pub fn mcp_cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        self.controls.cancel_sign_in();
        cx.notify();
    }

    pub(crate) fn set_vault_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.controls.vault(locked);
        cx.notify();
    }

    pub(crate) fn apply_controls(&mut self, update: ControlsUpdate, cx: &mut Context<Self>) {
        let commands = self.controls.apply(update);
        self.send_controls(commands, cx);
    }

    fn send_controls(&mut self, commands: Vec<ControlsCommand>, cx: &mut Context<Self>) {
        for command in commands {
            match (&self.host, &mut self.demo) {
                (Some(host), _) => {
                    host.send(Command::Controls(command));
                }
                (None, Some(demo)) => {
                    let answer = demo.controls.answer(command);
                    self.apply_controls(answer, cx);
                }
                (None, None) => {}
            }
        }
        cx.notify();
    }
}

fn command_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Panes {
    /// An answer for a session's controls; one for a session that is no longer shown is dropped.
    pub(crate) fn controls(&self, update: ControlsUpdate, cx: &mut Context<SessionStore>) {
        if let Some(pane) = self.get(update.session_id()) {
            pane.composer.update(cx, |c, cx| c.apply_controls(update, cx));
        }
    }
}
