//! What an agent asks one window to show (FUG-514): the watch of the workspace the window shows, and the requests that
//! arrived and no screen has taken yet. Shared by every module; none is named here.
//!
//! The frame says what to watch (`watch`), looks for a slot for each new request (`place`) and hands a request to its
//! screen (`take`). A request the user is to be asked about first (`ask`) stays here, for the view that asks
//! (`asking`), until it runs out. Nothing of a request is logged.

use std::rc::Rc;
use std::time::Duration;

use fugue_hostlink::{AgentCommand, AgentRequest, AgentUpdate, Command, Handle};
use gpui::{App, Context, EventEmitter, Task};

use crate::agent_requests::AgentRequests;
use crate::shown_union::WindowKey;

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
    /// `None` in the demo.
    host: Option<Handle>,
    /// What the host was last asked to watch: the workspace and the screens.
    asked: Option<(String, Vec<String>)>,
    requests: AgentRequests,
    /// Runs while something is held, and only then.
    timer: Option<Task<()>>,
    /// The time the host's expiry is read against, in milliseconds since the epoch.
    now: Rc<dyn Fn(&App) -> i64>,
}

impl EventEmitter<AgentEvent> for AgentStore {}

impl AgentStore {
    pub(crate) fn new(key: WindowKey, host: Option<Handle>) -> Self {
        let now = Rc::new(|_: &App| chrono::Utc::now().timestamp_millis());
        Self { key, host, asked: None, requests: AgentRequests::default(), timer: None, now }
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
    /// host is told when that changed, and what was held for another workspace is dropped.
    pub fn watch(&mut self, workspace: Option<&str>, screens: &[&str], cx: &mut Context<Self>) {
        let next = workspace.map(|id| (id.to_owned(), screens.iter().map(|screen| (*screen).to_owned()).collect()));
        if next == self.asked {
            return;
        }
        let moved = next.as_ref().map(|(id, _)| id) != self.asked.as_ref().map(|(id, _)| id);
        self.asked = next.clone();
        let owner = self.key.raw();
        self.send(match next {
            Some((workspace_id, screens)) => AgentCommand::Watch { owner, workspace_id, screens },
            None => AgentCommand::Unwatch { owner },
        });
        if moved {
            self.drop_all(cx);
        }
    }

    /// The workspace the host watches for this window.
    pub fn watched(&self) -> Option<&str> {
        self.asked.as_ref().map(|(id, _)| id.as_str())
    }

    /// The vault locked, or the window is gone: every request and value held here is dropped.
    pub(crate) fn drop_all(&mut self, cx: &mut Context<Self>) {
        if self.requests.clear() {
            self.timer = None;
            cx.notify();
        }
    }

    pub(crate) fn apply(&mut self, update: AgentUpdate, cx: &mut Context<Self>) {
        match update {
            // One that was on its way when the window moved on is of no use.
            AgentUpdate::Request { request, .. } => {
                if self.watched() == Some(request.workspace_id.as_str()) {
                    self.hold(*request, cx);
                }
            }
            // The user asked for it, whatever the window shows.
            AgentUpdate::Got { request_id, result, .. } => match result {
                Ok(request) => {
                    if !self.hold(*request, cx) {
                        cx.emit(AgentEvent::Gone { request_id });
                    }
                }
                Err(failure) if failure.code == "not_found" => cx.emit(AgentEvent::Gone { request_id }),
                Err(_) => cx.emit(AgentEvent::Unread { request_id }),
            },
        }
    }

    fn hold(&mut self, request: AgentRequest, cx: &mut Context<Self>) -> bool {
        let now = self.now_ms(cx);
        let held = self.requests.add(request, now);
        if held {
            self.arm(cx);
            cx.notify();
        }
        held
    }

    /// Waits for the next request to run out.
    fn arm(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.requests.next_expiry() else {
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
                this.arm(cx);
            })
            .ok();
        }));
    }

    /// The requests that wait for a screen or an answer of the user, oldest first.
    pub fn held(&self) -> impl Iterator<Item = &AgentRequest> {
        self.requests.iter()
    }

    /// The screens of the requests that arrived since this was last asked: the frame looks for their slots once.
    pub fn place(&mut self) -> Vec<String> {
        self.requests.place()
    }

    /// The requests no screen took and no question holds: they wait for their slot to be on screen.
    pub fn waiting(&self) -> impl Iterator<Item = &AgentRequest> {
        self.requests.waiting(false)
    }

    /// The requests that wait for a yes of the user (unsaved edits, or a saved item the session did not open): the
    /// view that asks takes one (`take`) or says no to it (`decline`).
    pub fn asking(&self) -> impl Iterator<Item = &AgentRequest> {
        self.requests.waiting(true)
    }

    pub fn ask(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if self.requests.ask(request_id) {
            cx.notify();
        }
    }

    /// Hands a request over to its screen (or to the view that asks the user first). `None` when it is gone.
    pub fn take(&mut self, request_id: &str, cx: &mut Context<Self>) -> Option<AgentRequest> {
        let now = self.now_ms(cx);
        let taken = self.requests.take(request_id, now);
        if taken.is_some() {
            self.arm(cx);
            cx.notify();
        }
        taken
    }

    /// The user said no to `request`: it goes, and the session stays quiet about this screen and target for a while.
    pub fn decline(&mut self, request: &AgentRequest, cx: &mut Context<Self>) {
        self.take(&request.request_id, cx);
        let (session_id, screen, target) = (request.session_id.clone(), request.screen.clone(), request.target.clone());
        self.send(AgentCommand::Mute { session_id, screen, target });
    }

    /// Reads the request that waits under `request_id`, of a session of `workspace_id`: the card of an action. It then
    /// arrives as any request does; one that no longer waits is said with `AgentEvent::Gone`.
    pub fn open_request(&mut self, request_id: &str, workspace_id: &str) {
        let (owner, request_id, workspace_id) = (self.key.raw(), request_id.to_owned(), workspace_id.to_owned());
        self.send(AgentCommand::Get { owner, workspace_id, request_id });
    }

    /// A request as the link hands it out, for the tests of the app.
    #[cfg(any(test, feature = "test-support"))]
    pub fn report(&mut self, request: AgentRequest, cx: &mut Context<Self>) {
        self.apply(AgentUpdate::Request { owner: self.key.raw(), request: Box::new(request) }, cx);
    }

    /// The host's answer that nothing waits under this id.
    #[cfg(any(test, feature = "test-support"))]
    pub fn report_gone(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let result = Err(fugue_hostlink::RpcFailure { code: "not_found".to_owned() });
        self.apply(AgentUpdate::Got { owner: self.key.raw(), request_id: request_id.to_owned(), result }, cx);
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
