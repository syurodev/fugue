//! The Claude CLI's own login as the login service drives it, and the `login` topic.

use std::sync::Arc;

use fugue_claude::ClaudeAdapter;
use fugue_login::{BoxFuture, Config, LoginControl, LoginService, LoginState, LoginVendor, Progress, Started};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use fugue_vendor_contract::{AccountHome, LoginRun, LoginState as VendorLogin};
use tokio_util::sync::CancellationToken;

use super::check::Checks;
use super::view::{go_escape, go_json};
use super::CLAUDE;
use crate::config::LogLevel;
use crate::events::{Event, EventHub};
use crate::log::HostLogger;

const TOPIC: &str = "login";
const TOPIC_RING: usize = 64;

pub(super) struct ClaudeLogin {
    adapter: ClaudeAdapter,
    checks: Arc<Checks>,
}

impl ClaudeLogin {
    pub(super) fn new(adapter: ClaudeAdapter, checks: Arc<Checks>) -> Self {
        Self { adapter, checks }
    }
}

/// The process of one `claude auth login`. Dropping it stops the tree.
struct Run(LoginRun);

impl LoginControl for Run {
    fn write_code<'a>(&'a self, code: &'a Secret<String>) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.write_code(code))
    }

    fn exit(&self) -> BoxFuture<'_, Option<i32>> {
        Box::pin(self.0.wait())
    }

    fn stop<'a>(&'a self, stopping: &'a CancellationToken) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.stop(stopping))
    }
}

impl LoginVendor for ClaudeLogin {
    fn accepts_code(&self) -> bool {
        true
    }

    fn needs_terminal(&self) -> bool {
        false
    }

    fn start<'a>(&'a self, stopping: &'a CancellationToken) -> BoxFuture<'a, Result<Started, Error>> {
        Box::pin(async move {
            let mut run = self.adapter.login(&AccountHome::default(), stopping).await?;
            let lines = run.take_lines().ok_or_else(|| Error::new(Code::Internal, "the login output is already taken"))?;
            Ok(Started { lines, control: Arc::new(Run(run)) })
        })
    }

    /// A probe of its own, not a shared one: one that began before the login ended knows nothing
    /// of it.
    fn logged_in<'a>(&'a self, stopping: &'a CancellationToken) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.checks.probe(CLAUDE, stopping).await.1 == VendorLogin::LoggedIn })
    }
}

/// The service over `claude`, with its topic registered.
pub(super) fn open(
    hub: &Arc<EventHub>,
    logger: &Arc<HostLogger>,
    claude: Arc<dyn LoginVendor>,
    ids: Arc<dyn IdGenerator>,
) -> Result<Arc<LoginService>, Error> {
    let (published, events) = (Arc::downgrade(hub), Arc::clone(logger));
    let publish = Box::new(move |progress: &Progress| {
        let Some(hub) = published.upgrade() else { return };
        let Ok(payload) = go_json(progress) else { return };
        let mut event = Event::new("login.progress", payload);
        // How it ended is never replaced by a later event.
        if matches!(progress.state, LoginState::Started | LoginState::Waiting) {
            event = event.latest_for_key(&progress.vendor);
        }
        match hub.publish(TOPIC, event) {
            Ok(()) => events.log(LogLevel::Info, &format!("vendor login progress: {} {:?}", progress.vendor, progress.state)),
            Err(error) => events.log(LogLevel::Warn, &format!("publish a login event: {}", error.code())),
        }
    });
    let reports = Arc::clone(logger);
    let report = Box::new(move |error: &Error| reports.log(LogLevel::Warn, &format!("stop a login process: {}", error.code())));
    let vendors = [(CLAUDE.to_owned(), Some(claude))].into_iter().collect();
    let service = Arc::new(LoginService::new(Config::default(), vendors, ids, publish, report));
    let snapshot = Arc::downgrade(&service);
    hub.register_ephemeral(TOPIC, TOPIC_RING, move || {
        let service = snapshot.upgrade().ok_or_else(|| Error::new(Code::Internal, "the login service is gone"))?;
        service.snapshot().map(go_escape)
    })?;
    Ok(service)
}
