//! Open, prefill, mute and list. The order of the checks is in the guide (`lib.rs`).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code as ErrorCode, Error};
use fugue_platform::ids::IdGenerator;

use crate::draft;
use crate::module::{At, Found, Load, TargetError, UiModule};
use crate::ports::{AuditEntry, Delivery, Filled, Ports, SessionInfo, UiEvent, Verb};
use crate::registry::{ModuleScreens, Registry};
use crate::reply::{refused, Code, Refusal, Status};
use crate::requests::Requests;
use crate::results::Results;
use crate::screen::Screen;
use crate::state::{Shown, State};
use crate::text::is_clean;
use crate::value::{Draft, Saved, Target};
use crate::{MAX_LABEL_CHARS, REQUEST_TTL};

/// Checks, limits, audits and delivers. It starts no task and runs no action.
pub struct Service {
    pub(crate) ports: Arc<dyn Ports>,
    pub(crate) clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    pub(crate) registry: Registry,
    pub(crate) results: Arc<Results>,
    state: Mutex<State>,
    pub(crate) requests: Arc<Requests>,
    /// Held while a request is put before the user, so that two of the same cannot both be.
    pub(crate) asking: Mutex<()>,
}

/// A request on a screen that passed its checks.
pub(crate) struct Prepared {
    pub(crate) found: Found,
    pub(crate) draft: Vec<Filled>,
    pub(crate) shown: Shown,
}

impl Prepared {
    /// A form an agent filled reads nothing by itself: what it would read with is the agent's.
    pub(crate) fn load(&self) -> Load {
        match self.draft.is_empty() {
            true => self.found.load,
            false => Load::OnClick,
        }
    }
}

/// One request as it arrived.
struct Attempt<'a> {
    verb: Verb,
    session_id: &'a str,
    screen: &'a str,
    target: Target,
    view: Option<&'a str>,
    draft: Draft,
    /// Shows a kept result, on the item kept with it: then `target` is empty.
    result_id: Option<&'a str>,
    /// The arguments did not parse.
    malformed: bool,
}

impl<'a> Attempt<'a> {
    fn new(verb: Verb, session_id: &'a str, screen: &'a str, target: Target) -> Self {
        Self { verb, session_id, screen, target, view: None, draft: Draft::new(), result_id: None, malformed: false }
    }
}

impl Service {
    pub fn new(ports: Arc<dyn Ports>, clock: Arc<dyn Clock>, ids: Arc<dyn IdGenerator>, results: Arc<Results>) -> Self {
        let (registry, state, requests, asking) = Default::default();
        Self { ports, clock, ids, registry, results, state, requests, asking }
    }

    /// See [`Registry::register`].
    pub fn register(&self, module: Arc<dyn UiModule>) -> Result<(), Error> {
        self.registry.register(module)
    }

    /// Every module with its screens, or the one named. It is not limited and reads no item.
    pub fn list(&self, module: Option<&str>) -> Result<Vec<ModuleScreens>, Refusal> {
        let mut modules = self.registry.modules();
        if let Some(name) = module {
            modules.retain(|listed| listed.module == name);
            if modules.is_empty() {
                return Err(refused(Code::UnknownModule));
            }
        }
        Ok(modules)
    }

    /// Asks the app to show a screen: a new form for an empty target, else that item.
    pub async fn open(&self, session_id: &str, screen: &str, target: Target, view: Option<&str>) -> Result<Status, Refusal> {
        let mut attempt = Attempt::new(Verb::Open, session_id, screen, target);
        attempt.view = view;
        self.handle(attempt).await
    }

    /// Asks the app to show a kept result on its screen (see [`Service::put_result`]). It takes no
    /// target: the result keeps its own. The app reads that result and nothing else by itself.
    pub async fn open_result(&self, session_id: &str, screen: &str, result_id: &str) -> Result<Status, Refusal> {
        let mut attempt = Attempt::new(Verb::Open, session_id, screen, Target::default());
        attempt.result_id = Some(result_id);
        self.handle(attempt).await
    }

    /// Asks the app to show a screen with the draft in its fields. The user saves.
    pub async fn prefill(&self, session_id: &str, screen: &str, target: Target, draft: Draft) -> Result<Status, Refusal> {
        let mut attempt = Attempt::new(Verb::Prefill, session_id, screen, target);
        attempt.draft = draft;
        self.handle(attempt).await
    }

    /// Counts and refuses a request whose arguments did not parse, so that probing is limited too.
    pub async fn malformed(&self, session_id: &str, verb: Verb) -> Refusal {
        let mut attempt = Attempt::new(verb, session_id, "", Target::default());
        attempt.malformed = true;
        match self.handle(attempt).await {
            Err(refusal) => refusal,
            Ok(_) => refused(Code::InvalidValue),
        }
    }

    /// The user declined a draft: the session is silenced on this screen and target for a while.
    /// It opens and fills nothing. The caller has checked that the app asks.
    pub async fn mute(&self, session_id: &str, screen: &str, target: Target) -> Result<(), Error> {
        let invalid = |message: &'static str| Error::new(ErrorCode::InvalidArgument, message);
        let (_, screen) = self.registry.screen(screen).ok_or_else(|| invalid("the screen is not registered"))?;
        if screen.target_refusal(&target).is_some() {
            return Err(invalid("the target does not fit the screen"));
        }
        self.ports.session(session_id).await?;
        let now = self.clock.now();
        self.state().mute(now, Shown::new(session_id, screen.id, target));
        Ok(())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The session, with its label made fit to show.
    pub(crate) async fn session_info(&self, session_id: &str) -> Result<SessionInfo, Error> {
        let mut info = self.ports.session(session_id).await?;
        info.label = info.label.chars().filter(|c| is_clean(c.encode_utf8(&mut [0; 4]))).take(MAX_LABEL_CHARS).collect();
        Ok(info)
    }

    /// Counts one request against the rate limit.
    pub(crate) fn admit(&self, session_id: &str, workspace_id: &str) -> Result<(), Refusal> {
        let now = self.clock.now();
        let admitted = self.state().admit(now, session_id, workspace_id);
        admitted.map_err(|wait| {
            // Rounded up: a caller that waits this long is admitted.
            let retry_after = Duration::from_secs(wait.as_secs() + u64::from(wait.subsec_nanos() > 0));
            Refusal::Rule { code: Code::RateLimited, field: String::new(), retry_after }
        })
    }

    pub(crate) fn opened(&self, shown: &Shown) -> bool {
        let now = self.clock.now();
        self.state().opened(now, shown)
    }

    fn muted(&self, shown: &Shown) -> bool {
        let now = self.clock.now();
        self.state().muted(now, shown)
    }

    /// The item and the draft of a request on `screen`, checked; `None` while the user's no to a
    /// draft for them holds. The caller has checked the shape of the target. `kept` names a result,
    /// whose item is then the one.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn prepare(
        &self,
        session_id: &str,
        module: &dyn UiModule,
        screen: &Screen,
        at: At<'_>,
        kept: Option<&str>,
        target: &Target,
        draft: &Draft,
    ) -> Result<Option<Prepared>, Refusal> {
        let found = match kept {
            Some(id) => self.kept_item(session_id, at.workspace, screen.id, id)?,
            // Nothing is named, so the screen shows what it would show the user.
            None if target.is_empty() => Found { target: Target::default(), saved: Saved::new(), load: Load::Auto },
            None => named(module, screen, at, target).await?,
        };
        let shown = Shown::new(session_id, screen.id, found.target.clone());
        // The time is read again: the lookup may have taken a while.
        if self.muted(&shown) {
            return Ok(None);
        }
        let draft = draft::checked(self.ports.as_ref(), module, at, screen, draft, &found.saved).await?;
        // Asked again: the checks above wait, and the user may have said no meanwhile.
        Ok((!self.muted(&shown)).then_some(Prepared { found, draft, shown }))
    }

    /// Runs one request and records what came of it.
    async fn handle(&self, attempt: Attempt<'_>) -> Result<Status, Refusal> {
        let info = self.session_info(attempt.session_id).await.map_err(Refusal::Failed)?;
        let (screen, fields) = match self.registry.screen(attempt.screen) {
            Some((_, screen)) => {
                let sent = screen.fields.iter().map(|field| field.name).filter(|name| attempt.draft.contains_key(*name));
                (screen.id, sent.collect())
            }
            None => ("", Vec::new()),
        };
        let (session_id, workspace_id) = (attempt.session_id.to_string(), info.workspace_id.clone());
        let mut entry = AuditEntry { session_id, workspace_id, screen, verb: attempt.verb, fields, result: "" };
        let outcome = self.run(attempt, info).await;
        entry.result = match &outcome {
            Ok(status) => status.as_str(),
            Err(Refusal::Rule { code, .. }) => code.as_str(),
            // The stable code alone: a message may quote what was read.
            Err(Refusal::Failed(error)) => error.code().as_str(),
        };
        self.ports.audit(entry);
        outcome
    }

    async fn run(&self, attempt: Attempt<'_>, info: SessionInfo) -> Result<Status, Refusal> {
        self.admit(attempt.session_id, &info.workspace_id)?;
        if attempt.malformed {
            return Err(refused(Code::InvalidValue));
        }
        let (module, screen) = self.registry.screen(attempt.screen).ok_or_else(|| refused(Code::UnknownScreen))?;
        let view = match attempt.view {
            None => None,
            Some(asked) => {
                let known = screen.views.iter().copied().find(|view| *view == asked);
                Some(known.ok_or_else(|| refused(Code::UnknownView))?)
            }
        };
        // With the vault locked no value can be checked for a secret, so none passes.
        // A lock drops every result, so a locked vault is answered before one is looked for.
        let mark = self.ports.unlock_mark();
        let of_vault = !attempt.draft.is_empty() || attempt.result_id.is_some();
        if (screen.needs_vault || of_vault) && mark.is_none() {
            return Err(refused(Code::VaultLocked));
        }
        if let Some(code) = screen.target_refusal(&attempt.target) {
            return Err(refused(code));
        }
        // A view is of an item: where a screen has items, one is named.
        if view.is_some() && attempt.target.is_empty() && !screen.target.is_empty() {
            return Err(refused(Code::InvalidTarget));
        }
        let at = At { screen: screen.id, workspace: &info.workspace_id };
        let checked = self.prepare(attempt.session_id, module.as_ref(), &screen, at, attempt.result_id, &attempt.target, &attempt.draft);
        let Some(prepared) = checked.await? else { return Ok(Status::Declined) };
        let request_id =
            self.ids.new_id().map_err(|err| Refusal::Failed(Error::wrap(ErrorCode::Internal, "allocate a request id", err)))?;
        let now = self.clock.now();
        let opened_by_session = self.opened(&prepared.shown);
        let (load, shown) = (prepared.load(), prepared.shown);
        // A lock between here and the delivery drops a draft, and the result an event names.
        let mark = mark.filter(|_| of_vault);
        let event = UiEvent {
            request_id,
            result_id: attempt.result_id.unwrap_or_default().to_string(),
            session_id: attempt.session_id.to_string(),
            session_label: info.label.clone(),
            screen: screen.id,
            title: screen.title,
            target: prepared.found.target,
            view,
            load,
            opened_by_session,
            expires_at: now + REQUEST_TTL,
            draft: prepared.draft,
            action: None,
        };
        match self.ports.publish(&info.workspace_id, event, mark) {
            Delivery::Delivered => {
                // A result shown is not the item opened: a draft for it is still asked about.
                if attempt.verb == Verb::Open && attempt.result_id.is_none() {
                    self.state().remember(now, shown);
                }
                Ok(Status::Delivered)
            }
            Delivery::NoWindow => Ok(Status::NoWindow),
            Delivery::NotSupported => Ok(Status::NotSupported),
            Delivery::Locked => Err(refused(Code::VaultLocked)),
        }
    }
}

/// The item a target names, as its module knows it.
async fn named(module: &dyn UiModule, screen: &Screen, at: At<'_>, target: &Target) -> Result<Found, Refusal> {
    let found = module.resolve(at, target).await.map_err(|error| match error {
        TargetError::NotVisible => refused(Code::TargetNotVisible),
        TargetError::Failed(error) => Refusal::Failed(error),
    })?;
    // This target goes to the app, and is muted and remembered: an empty one would mean a new form.
    if found.target.is_empty() || screen.target_refusal(&found.target).is_some() {
        let wrong = "the module answered a target that is not one of its screen";
        return Err(Refusal::Failed(Error::new(ErrorCode::Internal, wrong)));
    }
    Ok(found)
}
