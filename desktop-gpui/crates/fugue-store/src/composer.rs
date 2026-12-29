//! The composer store: a GPUI model over `ComposerState` that sends the user's gestures to the link as commands and
//! folds the answers back in. The view observes it and never sees the hostlink. The rules are in
//! `composer_model.rs` and `composer_write.rs`, the wording in `composer_words.rs`.
//! The typed text stays in the view's input. It is emptied only on `ComposerEvent::Clear`, which the model raises when
//! the host accepted the prompt; a failure leaves it and shows the host's reason inline.

use std::time::Duration;

use fugue_hostlink::{ComposerCommand, ComposerUpdate, Handle, MenuAnswer, VendorKind};
use gpui::{Context, EventEmitter, Task};

use crate::composer_model::{ComposerState, Effect, Handoff, Target};
use crate::composer_typed::TypedText;
use crate::controls_model::Controls;
use crate::demo_composer::DemoComposer;
use crate::session_tree_model::SETTLE;

/// How often a draft is read again while the host says a model listing runs.
const LISTING_POLL: Duration = Duration::from_millis(1000);

/// What a view or the session store reacts to besides a plain redraw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposerEvent {
    /// The host accepted this prompt (trimmed) typed for this key: the view empties its input if it shows that key and
    /// still holds exactly that text. Text typed on since stays.
    Clear { key: String, text: String },
    /// A draft started this session: open it.
    Open(String),
    /// A draft started a session but its first send failed: the session's own composer takes this over.
    Handoff(Box<Handoff>),
    /// Text for the input that shows this key, handed on after the input was already built: the view adds it below
    /// what the user typed, or sets it when the input is empty.
    Restore { key: String, text: String },
    /// A view reported this text typed for this key (FUG-430): another view of the same composer, in another window, shows it.
    Typed { key: String, text: String },
    /// A caret menu's read answered (FUG-579): the view that asked under this ticket takes it.
    Menu { ticket: u64, answer: Result<MenuAnswer, ()> },
    /// The sessions signal came: a command list may have changed.
    CommandsStale,
}

pub struct ComposerStore {
    pub(crate) state: ComposerState,
    /// What the app wants shown; the view moves its input over and then calls `sync`.
    wanted: Target,
    /// The text typed for the target, as the views last reported it (`composer_typed.rs`).
    pub(crate) typed: TypedText,
    /// `None` in demo mode: nothing is sent, and `demo` answers in the host's place.
    pub(crate) host: Option<Handle>,
    /// The demo's made-up host (`demo_composer.rs`); `None` with a real one.
    pub(crate) demo: Option<DemoComposer>,
    /// Names this composer in the draft reads and starts it sends; their answers come back to it alone (`requester.rs`).
    pub(crate) requester: u64,
    _settle: Option<Task<()>>,
    _poll: Option<Task<()>>,
    /// The shown session's context usage and MCP servers (`controls_store.rs`).
    pub(crate) controls: Controls,
}

impl EventEmitter<ComposerEvent> for ComposerStore {}

impl ComposerStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self {
            state: ComposerState::default(),
            wanted: Target::None,
            typed: TypedText::default(),
            demo: host.is_none().then(DemoComposer::from_env),
            host,
            requester: crate::requester::next_token(),
            _settle: None,
            _poll: None,
            controls: Controls::default(),
        }
    }

    /// The token this composer's draft reads and starts carry.
    pub fn requester(&self) -> u64 {
        self.requester
    }

    /// The vault is locked, as last told.
    pub fn vault_locked(&self) -> bool {
        self.controls.locked()
    }

    pub fn state(&self) -> &ComposerState {
        &self.state
    }

    pub fn is_live(&self) -> bool {
        self.host.is_some()
    }

    /// The app wants this target shown. The view calls `sync` with its input's key and text.
    pub fn want(&mut self, target: Target, cx: &mut Context<Self>) {
        self.state.want_target(&target);
        if self.wanted != target {
            self.wanted = target;
            cx.notify();
        }
    }

    /// The app wants a draft shown with this choice picked: a new session like another. A draft that is shown already takes
    /// the choice at once; one that is not takes it when its view moves over.
    pub fn want_seeded(&mut self, target: Target, choice: fugue_hostlink::Choice, cx: &mut Context<Self>) {
        let commands = self.state.seed_for(&target, choice);
        self.send_all(commands, cx);
        self.want(target, cx);
        cx.notify();
    }

    pub fn wants_other(&self) -> bool {
        self.wanted != *self.state.target()
    }

    /// Shows the wanted target and returns the text kept for it (empty for none), or `None` when the input shows it
    /// already. `key` and `text` are the input's now.
    pub fn sync(&mut self, key: Option<&str>, text: &str, cx: &mut Context<Self>) -> Option<String> {
        let (restored, commands) = self.state.show(self.wanted.clone(), key, text);
        self.send_all(commands, cx);
        self.demo_stopped(cx);
        self.observe_controls();
        cx.notify();
        self.restore_draft(restored, cx)
    }

    fn send_all(&mut self, commands: Vec<ComposerCommand>, cx: &mut Context<Self>) {
        for command in commands {
            self.send(command, cx);
        }
    }

    fn fresh() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    /// Enter or the Send button. `None` when no request left, else whether the one that did goes into the running
    /// turn; the text stays until the host accepts it.
    pub fn submit(&mut self, text: &str, cx: &mut Context<Self>) -> Option<bool> {
        let Some(command) = self.state.submit(text, &Self::fresh()) else {
            cx.notify();
            return None;
        };
        let steers = matches!(command, ComposerCommand::Steer { .. });
        self.send(command, cx);
        Some(steers)
    }

    /// Sends a command and keeps what a repeat of it needs.
    pub(crate) fn send(&mut self, command: ComposerCommand, cx: &mut Context<Self>) {
        if self.host.is_none() {
            // The demo's `sending` never answers, and Stop is offered for that as with a host.
            self.arm_stop(&command, cx);
            self.demo_answer(command, cx);
            return;
        }
        let command = command.stamped(self.requester);
        self.state.remember(&command);
        self.post(command, cx);
    }

    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.state.interrupt(&Self::fresh()) {
            self.send(command, cx);
        }
    }

    /// The banner's and the header's Resume.
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.state.resume(&Self::fresh()) {
            self.send(command, cx);
        }
    }

    /// The banner's Close.
    pub fn close_session(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.state.close_session(&Self::fresh()) {
            self.send(command, cx);
        }
    }

    pub fn cancel_queued(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.state.cancel_queued(&Self::fresh()) {
            self.send(command, cx);
        }
    }

    /// The cross on one prompt the host holds.
    pub fn cancel_prompt(&mut self, prompt_id: &str, cx: &mut Context<Self>) {
        if let Some(command) = self.state.cancel_prompt(prompt_id, &Self::fresh()) {
            self.send(command, cx);
        }
    }

    /// Cancel all of the prompts the host holds; with none held it dismisses the host's notice.
    pub fn cancel_all_prompts(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.state.cancel_all_prompts(&Self::fresh()) {
            self.send(command, cx);
        }
    }

    pub fn set_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        if let Some(command) = self.state.set_mode(mode, &Self::fresh()) {
            self.send(command, cx);
        }
    }

    pub fn set_model(&mut self, model: &str, cx: &mut Context<Self>) {
        if let Some(command) = self.state.set_model(model, &Self::fresh()) {
            self.send(command, cx);
        }
    }

    /// A model id typed by hand, for a running session; the host checks it.
    pub fn set_custom_model(&mut self, model: &str, cx: &mut Context<Self>) {
        if let Some(command) = self.state.set_custom_model(model, &Self::fresh()) {
            self.send(command, cx);
        }
    }

    pub fn set_effort(&mut self, effort: &str, cx: &mut Context<Self>) {
        if let Some(command) = self.state.set_effort(effort, &Self::fresh()) {
            self.send(command, cx);
        }
    }

    /// The model chip opened: the host's menu for this vendor is read again.
    pub fn open_model_menu(&mut self, cx: &mut Context<Self>) {
        let commands = if matches!(self.state.target(), Target::Draft(_)) { self.state.read_draft() } else { self.state.read_models() };
        self.send_all(commands, cx);
    }

    pub fn pick_model(&mut self, vendor: VendorKind, model: &str, cx: &mut Context<Self>) {
        let commands = self.state.pick_model(vendor, model);
        self.send_all(commands, cx);
        cx.notify();
    }

    pub fn pick_effort(&mut self, effort: &str, cx: &mut Context<Self>) {
        let commands = self.state.pick_effort(effort);
        self.send_all(commands, cx);
        cx.notify();
    }

    pub fn pick_root(&mut self, root: &str, cx: &mut Context<Self>) {
        let commands = self.state.pick_root(root);
        self.send_all(commands, cx);
        cx.notify();
    }

    pub fn pick_draft_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        let commands = self.state.pick_draft_mode(mode);
        self.send_all(commands, cx);
        cx.notify();
    }

    pub fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.state.dismiss_error();
        cx.notify();
    }

    /// The stopped banner's failure line.
    pub fn dismiss_banner_error(&mut self, cx: &mut Context<Self>) {
        self.state.dismiss_banner_error();
        cx.notify();
    }

    /// The `vendor-sessions` signal that also feeds the tree.
    pub fn signal(&mut self, cx: &mut Context<Self>) {
        cx.emit(ComposerEvent::CommandsStale);
        let commands = self.state.signal();
        self.send_all(commands, cx);
    }

    /// The `workspaces` topic: a draft's folders and vendors may have changed, so the host's draft is read again.
    pub fn workspaces_changed(&mut self, cx: &mut Context<Self>) {
        let commands = self.state.read_draft();
        self.send_all(commands, cx);
    }

    /// True while a write waits for the host's answer.
    pub fn writing(&self) -> bool {
        self.state.writing()
    }

    /// Stops showing a session, so a view built later starts from the stash; writes in flight go on.
    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.state.unhold();
        self.state.detach();
        self.wanted = Target::None;
        self.controls = Controls::default();
        cx.notify();
    }

    /// The failure a dropped composer leaves for its session, to be given back with the text typed for it.
    pub fn leave(&mut self, session_id: &str, text: String) -> Option<Handoff> {
        self.state.take_handoff(session_id, text)
    }

    /// Keeps the text typed for a session this composer no longer shows, for when it is shown again.
    pub fn keep_text(&mut self, session_id: &str, text: String) {
        self.state.keep_text(session_id, text);
    }

    pub fn reconnected(&mut self, cx: &mut Context<Self>) {
        if let Some((key, text)) = self.state.reconnected() {
            cx.emit(ComposerEvent::Restore { key, text });
        }
        self.controls.forget();
        cx.notify();
    }

    pub fn apply(&mut self, update: ComposerUpdate, cx: &mut Context<Self>) {
        let Some(update) = Self::take_menu_answer(update, cx) else { return };
        let effect = match update {
            ComposerUpdate::Menu { .. } => Effect::default(),
            ComposerUpdate::Checked { ticket, result, .. } => self.files_checked(ticket, result, cx),
            ComposerUpdate::State { seq, session_id, result } => {
                self.state.on_state(seq, &session_id, result.map(|host| *host));
                self.settle(cx);
                let commands = self.state.read_label();
                self.send_all(commands, cx);
                Effect::default()
            }
            ComposerUpdate::Draft { seq, workspace_id, result, .. } => {
                let commands = self.state.on_draft(seq, &workspace_id, result);
                self.send_all(commands, cx);
                self.poll_listing(cx);
                Effect::default()
            }
            ComposerUpdate::Written { op, session_id, result } => self.state.on_written(op.into(), &session_id, result),
            ComposerUpdate::Hurried { session_id, item_id, line, result, .. } => self.state.on_hurried(&session_id, &item_id, line, result),
            ComposerUpdate::Line { session_id, text } => {
                self.state.on_line(&session_id, text);
                Effect::default()
            }
            ComposerUpdate::Note { session_id, text } => {
                self.state.on_note(&session_id, text);
                Effect::default()
            }
            ComposerUpdate::Started { workspace_id, result, .. } => self.state.on_started(&format!("draft:{workspace_id}"), result),
        };
        self.observe_controls();
        let Effect { clear, sent_held, select, handoff, commands, resend, restore } = effect;
        self.send_all(commands, cx);
        if let Some(command) = resend {
            self.post(command.stamped(self.requester), cx);
        }
        self.check_files(cx);
        self.keep_drafts(clear.as_ref(), sent_held.as_ref(), cx);
        if let Some((key, text)) = clear {
            cx.emit(ComposerEvent::Clear { key, text });
        }
        if let Some((key, text)) = restore {
            cx.emit(ComposerEvent::Restore { key, text });
        }
        if let Some(handoff) = handoff {
            cx.emit(ComposerEvent::Handoff(Box::new(handoff)));
        }
        if let Some(id) = select {
            cx.emit(ComposerEvent::Open(id));
        }
        cx.notify();
    }

    /// After a round that ended with signals waiting, the next one starts after `SETTLE`.
    fn settle(&mut self, cx: &mut Context<Self>) {
        if self.state.take_settle() {
            self._settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SETTLE).await;
                this.update(cx, |store, cx| {
                    let commands = store.state.settled();
                    store.send_all(commands, cx);
                })
                .ok();
            }));
        }
    }

    /// The host says a model listing runs (a loading group): ask again in a second, as it asks.
    fn poll_listing(&mut self, cx: &mut Context<Self>) {
        let loading = self.state.draft().is_some_and(fugue_hostlink::Draft::loading)
            || self.state.models().is_some_and(fugue_hostlink::Draft::loading);
        if !loading {
            self._poll = None;
            return;
        }
        self._poll = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LISTING_POLL).await;
            this.update(cx, |store, cx| {
                let commands =
                    if matches!(store.state.target(), Target::Draft(_)) { store.state.read_draft() } else { store.state.read_models() };
                store.send_all(commands, cx);
            })
            .ok();
        }));
    }
}
