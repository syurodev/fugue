//! What an agent asks one window to show (FUG-514): the watch of the workspace the window shows, and the requests that
//! arrived and no screen has taken yet. Shared by every module; none is named here.
//!
//! The frame says what to watch (`watch`), looks for a slot for each new request (`unplaced`) and hands a request to
//! its screen (`take`). The request then stays known (`shown`) while the screen's page holds it. One the user is to be
//! asked about first (`ask`) stays here for the view that asks (`asking`): that view answers with `accept` or
//! `decline`. While its question is on screen (`on_screen`) it does not run out; it goes on a lock, a move to another
//! workspace, the end of its session or a newer request for its screen and target. Nothing of a request is logged.
//!
//! With two windows on one workspace the host sends a request to the one whose watch is newest, which need not be the
//! one the user is in.

use std::rc::Rc;
use std::time::Duration;

use fugue_hostlink::{AgentCommand, AgentRequest, AgentUpdate, Command, Handle, VaultEpoch};
use gpui::{App, Context, Entity, EventEmitter, Task};

use crate::agent_requests::{AgentRequests, AskReason};
use crate::shown_union::WindowKey;
use crate::vault::VaultStore;

#[path = "agent_stamp.rs"]
mod stamp;

/// What the window tells its frame beside the change of what it holds.
#[derive(Debug, PartialEq, Eq)]
pub enum AgentEvent {
    /// `open_request` found nothing: the request no longer waits.
    Gone { request_id: String },
    /// `open_request` could not ask the host, or what it sent cannot be shown.
    Unread { request_id: String },
}

pub struct AgentStore {
    key: WindowKey,
    /// Read for its epoch: what was asked for before a lock is not taken after it.
    vault: Entity<VaultStore>,
    /// `None` in the demo.
    host: Option<Handle>,
    /// What the host was last asked to watch: the workspace and the screens.
    asked: Option<(String, Vec<String>)>,
    /// The workspace the window shows, with a connection or without one.
    in_view: Option<String>,
    /// False while there is no connection. A watch lives as long as its connection, so none is asked for then.
    online: bool,
    requests: AgentRequests,
    /// Made in a state of the vault that is not read yet (`agent_stamp.rs`).
    ahead: Vec<stamp::Ahead>,
    /// A read of the status is out for them, and whether one of them came after it was sent.
    reading: Option<bool>,
    /// Runs while something is held, and only then.
    timer: Option<Task<()>>,
    /// The time the host's expiry is read against, in milliseconds since the epoch.
    now: Rc<dyn Fn(&App) -> i64>,
}

impl EventEmitter<AgentEvent> for AgentStore {}

impl AgentStore {
    pub(crate) fn new(key: WindowKey, host: Option<Handle>, vault: Entity<VaultStore>) -> Self {
        let now = Rc::new(|_: &App| chrono::Utc::now().timestamp_millis());
        Self {
            key,
            vault,
            host,
            asked: None,
            in_view: None,
            online: true,
            requests: AgentRequests::default(),
            ahead: Vec::new(),
            reading: None,
            timer: None,
            now,
        }
    }

    pub(crate) fn key(&self) -> WindowKey {
        self.key
    }

    pub fn now_ms(&self, cx: &App) -> i64 {
        (self.now)(cx)
    }

    fn send(&self, command: AgentCommand) {
        if let Some(host) = &self.host {
            host.send(Command::Agent(command));
        }
    }

    /// The window shows `workspace` and can draw `screens`; `None` while it shows none, or nothing may be shown. The
    /// host is told when that changed, and what is held for another workspace is dropped once the window has moved.
    pub fn watch(&mut self, workspace: Option<&str>, screens: &[&str], cx: &mut Context<Self>) {
        // A move is to another workspace, or away from the one being watched. With no connection, or before the new
        // one is asked, none being known is no move.
        let dropped = match workspace {
            Some(id) if self.in_view.as_deref() != Some(id) => {
                self.in_view = Some(id.to_owned());
                self.ahead.retain(|ahead| ahead.asked.is_some() || ahead.request.workspace_id == id);
                self.requests.keep_workspace(id)
            }
            None if self.asked.is_some() => {
                self.in_view = None;
                self.ahead.clear();
                self.requests.clear()
            }
            _ => false,
        };
        let next = workspace.filter(|_| self.online).map(|id| (id.to_owned(), screens.iter().map(|screen| (*screen).to_owned()).collect()));
        if next != self.asked {
            self.asked = next.clone();
            let owner = self.key.raw();
            self.send(match next {
                Some((workspace_id, screens)) => AgentCommand::Watch { owner, workspace_id, screens },
                None => AgentCommand::Unwatch { owner },
            });
        }
        if dropped {
            self.arm(cx);
            cx.notify();
        }
    }

    /// The link's state. A lost connection took the watch with it, so the next one is asked for anew.
    pub(crate) fn set_online(&mut self, online: bool) {
        // The demo has no link to lose.
        if self.host.is_none() {
            return;
        }
        if !online {
            // An answer to a read that was out does not come.
            (self.asked, self.reading) = (None, None);
        }
        self.online = online;
    }

    /// The workspace the host watches for this window.
    pub fn watched(&self) -> Option<&str> {
        self.asked.as_ref().map(|(id, _)| id.as_str())
    }

    /// The workspace the window showed last, which a lost connection does not change.
    pub fn in_view(&self) -> Option<&str> {
        self.in_view.as_deref()
    }

    /// These sessions are gone from the host.
    pub(crate) fn forget_sessions(&mut self, session_ids: &[String], cx: &mut Context<Self>) {
        self.ahead.retain(|ahead| !session_ids.contains(&ahead.request.session_id));
        if self.requests.forget_sessions(session_ids) {
            self.arm(cx);
            cx.notify();
        }
    }

    pub(crate) fn apply(&mut self, update: AgentUpdate, cx: &mut Context<Self>) {
        match update {
            // One that was on its way when the window moved on is of no use.
            AgentUpdate::Request { request, .. } => {
                if self.watched() == Some(request.workspace_id.as_str()) {
                    self.admit(*request, None, cx);
                }
            }
            // The user asked for it, whatever the window shows.
            // One read before a lock may be answered after the unlock: the lock dropped it.
            AgentUpdate::Got { asked_in, .. } if asked_in != self.epoch(cx) => {}
            AgentUpdate::Got { request_id, result, .. } => match result {
                Ok(request) => self.admit(*request, Some(request_id), cx),
                Err(failure) if failure.code == "not_found" => cx.emit(AgentEvent::Gone { request_id }),
                Err(_) => cx.emit(AgentEvent::Unread { request_id }),
            },
        }
    }

    fn hold(&mut self, request: AgentRequest, pressed: bool, cx: &mut Context<Self>) -> bool {
        let now = self.now_ms(cx);
        let held = self.requests.add(request, pressed, now);
        if held {
            self.arm(cx);
            cx.notify();
        }
        held
    }

    /// Waits for the next request to run out.
    fn arm(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.requests.next_expiry().into_iter().chain(self.next_ahead_expiry()).min() else {
            self.timer = None;
            return;
        };
        let wait = Duration::from_millis(u64::try_from(at - self.now_ms(cx)).unwrap_or(0).max(1));
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                let now = this.now_ms(cx);
                if this.requests.expire(now) {
                    cx.notify();
                }
                this.expire_ahead(now, cx);
                this.arm(cx);
            })
            .ok();
        }));
    }

    /// The requests that wait for a screen or an answer of the user, oldest first.
    pub fn held(&self) -> impl Iterator<Item = &AgentRequest> {
        self.requests.iter()
    }

    /// The requests that have had no slot yet, and whether the user asked for each (a card).
    pub fn unplaced(&self) -> impl Iterator<Item = (&Rc<AgentRequest>, bool)> {
        self.requests.unplaced()
    }

    /// The request has a slot now: none is looked for again.
    pub fn placed(&mut self, request_id: &str) {
        self.requests.placed(request_id);
    }

    /// The requests that wait for their screen to be on screen, with what the user has agreed to for each and whether
    /// the user asked.
    pub fn waiting(&self) -> impl Iterator<Item = (&Rc<AgentRequest>, AskReason, bool)> {
        self.requests.waiting()
    }

    /// The requests that wait for a yes or a no of the user, and why: the view that asks answers each with `accept`
    /// or `decline`.
    pub fn asking(&self) -> impl Iterator<Item = (&Rc<AgentRequest>, AskReason)> {
        self.requests.asking()
    }

    pub fn ask(&mut self, request_id: &str, reason: AskReason, cx: &mut Context<Self>) {
        if self.requests.ask(request_id, reason) {
            cx.notify();
        }
    }

    /// The questions of `request_ids` are drawn now, and no others: those wait for the user. One that left the screen
    /// after its time ran out is dropped.
    pub fn on_screen(&mut self, request_ids: &[String], cx: &mut Context<Self>) {
        if self.requests.set_on_screen(request_ids) {
            let now = self.now_ms(cx);
            if self.requests.expire(now) {
                cx.notify();
            }
            self.arm(cx);
        }
    }

    /// The user said yes: the frame hands the request to its screen as it does any other. False when it is gone.
    pub fn accept(&mut self, request_id: &str, cx: &mut Context<Self>) -> bool {
        let now = self.now_ms(cx);
        let accepted = self.requests.accept(request_id, now);
        if accepted {
            self.arm(cx);
            cx.notify();
        }
        accepted
    }

    /// The user said no: the request goes, and the session stays quiet about this screen and target for a while.
    pub fn decline(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if let Some(request) = self.take(request_id, cx) {
            let AgentRequest { session_id, screen, target, .. } = &*request;
            self.send(AgentCommand::Mute { session_id: session_id.clone(), screen: screen.clone(), target: target.clone() });
        }
    }

    /// Hands a request over to its screen. `None` when it is gone.
    pub fn take(&mut self, request_id: &str, cx: &mut Context<Self>) -> Option<Rc<AgentRequest>> {
        let now = self.now_ms(cx);
        let taken = self.requests.take(request_id, now);
        if taken.is_some() {
            self.arm(cx);
            cx.notify();
        }
        taken
    }

    /// The screen of `request` is being given it.
    pub fn record_shown(&mut self, request: Rc<AgentRequest>, newer: bool, cx: &mut Context<Self>) {
        self.requests.record(request, newer);
        cx.notify();
    }

    /// True when this request took the place of a draft the user had on screen.
    pub fn newer(&self, request_id: &str) -> bool {
        self.requests.newer(request_id)
    }

    /// The request a screen was given under `request_id`, until no view holds its page or the vault changes.
    pub fn shown(&self, request_id: &str) -> Option<&Rc<AgentRequest>> {
        self.requests.shown(request_id)
    }

    /// True when the user closed the banner of this request.
    pub fn dismissed(&self, request_id: &str) -> bool {
        self.requests.dismissed(request_id)
    }

    /// The user closed the banner of this request. The request stays known while the page holds it: the old and new
    /// values and an action's report still need it.
    pub fn dismiss(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if self.requests.dismiss(request_id) {
            cx.notify();
        }
    }

    /// The pages hold only these requests: what else screens were given is forgotten.
    pub fn keep_shown(&mut self, held: &[String], cx: &mut Context<Self>) {
        if self.requests.keep_shown(held) {
            cx.notify();
        }
    }

    /// Reads the request that waits under `request_id`, of a session of `workspace_id`: the card of an action. It then
    /// arrives as any request does; one that no longer waits is said with `AgentEvent::Gone`.
    pub fn open_request(&mut self, request_id: &str, workspace_id: &str, cx: &App) {
        let (owner, request_id, workspace_id) = (self.key.raw(), request_id.to_owned(), workspace_id.to_owned());
        self.send(AgentCommand::Get { owner, workspace_id, request_id, asked_in: self.epoch(cx) });
    }

    fn epoch(&self, cx: &App) -> VaultEpoch {
        self.vault.read(cx).state().epoch()
    }

    /// A made-up request as the link hands one out, for the demo: a store with a host takes none.
    pub fn demo_request(&mut self, request: AgentRequest, cx: &mut Context<Self>) {
        if self.host.is_none() {
            self.apply(AgentUpdate::Request { owner: self.key.raw(), request: Box::new(request) }, cx);
        }
    }

    /// A request as the link hands it out, for the tests of the app.
    #[cfg(any(test, feature = "test-support"))]
    pub fn report(&mut self, request: AgentRequest, cx: &mut Context<Self>) {
        self.apply(AgentUpdate::Request { owner: self.key.raw(), request: Box::new(request) }, cx);
    }

    /// The host's answer to `open_request`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn report_got(&mut self, request: AgentRequest, cx: &mut Context<Self>) {
        let (request_id, asked_in) = (request.request_id.clone(), self.epoch(cx));
        self.apply(AgentUpdate::Got { owner: self.key.raw(), request_id, asked_in, result: Ok(Box::new(request)) }, cx);
    }

    /// The host's answer that nothing waits under this id.
    #[cfg(any(test, feature = "test-support"))]
    pub fn report_gone(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let result = Err(fugue_hostlink::RpcFailure { code: "not_found".to_owned() });
        let (request_id, asked_in) = (request_id.to_owned(), self.epoch(cx));
        self.apply(AgentUpdate::Got { owner: self.key.raw(), request_id, asked_in, result }, cx);
    }

    /// Keeps the mutes this store sends from now on, for a window on a demo store: it has no link to send them to.
    #[cfg(any(test, feature = "test-support"))]
    pub fn keep_mutes(&mut self) -> impl FnMut() -> Vec<String> {
        let (handle, mut sent) = Handle::watched();
        self.host = Some(handle);
        move || {
            let mut mutes = Vec::new();
            while let Ok(command) = sent.try_recv() {
                if let Command::Agent(AgentCommand::Mute { session_id, screen, .. }) = command {
                    mutes.push(format!("{session_id} {screen}"));
                }
            }
            mutes
        }
    }

    /// Reads time from the test's own clock, so an expiry is reached by advancing it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn on_test_clock(&mut self, start_ms: i64, cx: &App) {
        let start = cx.background_executor().now();
        self.now = Rc::new(move |cx| {
            let passed = cx.background_executor().now().saturating_duration_since(start);
            start_ms + i64::try_from(passed.as_millis()).unwrap_or(i64::MAX)
        });
    }
}

#[cfg(test)]
#[path = "agent_store_tests.rs"]
mod tests;
