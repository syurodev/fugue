//! Purpose: the layer through which an agent opens a screen of the app, fills a form, or asks the
//! user to run an action. The user does the rest: reads, types what only they may type, and saves
//! or starts. It serves every module.
//! Owner: Fugue core maintainers (FUG-727).
//! Callers: `fugue-hostd`: the agent's screen tools (`services/sessiontools/ui_tools.rs`), the
//! app's RPCs and the ports (`services/ui/`), and each module's `ui.rs` and service.
//!
//! # One request
//!
//! agent tool -> [`Service::open`] or [`Service::prefill`] -> checks -> one [`UiEvent`] -> the
//! newest app window of the session's workspace -> the user.
//!
//! What a tool of a module produced takes the same way: the module keeps it with
//! [`Service::put_result`] and gives the agent the screen and the id, and [`Service::open_result`]
//! shows it.
//!
//! The checks run in this order and the first refusal wins: rate limit, screen and view, vault,
//! target ([`UiModule::resolve`]), mute, field names, sizes, each value (known secret, then the
//! rule of its [`Kind`]), the module's [`UiModule::check`], the mute again (the user may have said
//! no meanwhile), delivery.
//!
//! # One action the user starts
//!
//! agent tool -> [`Service::request`] (the same checks, then [`UiModule::effect`] against Plan mode)
//! -> a card in the chat and Inbox -> the user starts it on the screen -> the module's service calls
//! [`Service::start`] and reports on the [`Running`] it gets -> the agent reads the [`Report`].
//!
//! `waiting` -> `running` -> `done` or `outcome_unknown`; or `waiting` -> `declined`, `expired` or
//! `withdrawn`, where nothing ran.
//!
//! # Rules that may never break
//!
//! - Nothing here saves, deletes or runs anything: the user is the last to confirm.
//! - Only a module's service claims a request, once, and only its handle reports an outcome: no
//!   client and no agent can say that something ran or how it went.
//! - A lost call cancels nothing, and the same ask never puts a second request before the user: it
//!   could run twice. An end counts as heard once the host has answered a call with it; nothing
//!   proves that the agent got the answer.
//! - A call of a run that has ended makes no request and joins none.
//! - Every text for the agent is masked; no text of a request survives a lock of the vault.
//! - No field takes a secret value: an agent's text is kept and shown in places a secret must not
//!   reach.
//! - One bad field refuses the whole draft: a half filled form misleads the user.
//! - A refusal and the audit hold registered names only, never a value: both are read by others.
//! - With the vault locked no value passes and nothing waits: no value can be checked for a secret.
//! - "Not there" and "not visible here" are one refusal: else an agent learns what other
//!   workspaces hold.
//! - A request names its target or a kept result, or means a new form. The host never guesses.
//! - This layer gives an agent no data of a result. Your tool answers the `screen` and the
//!   `result_id`; what else it tells the agent keeps to your module's own limits and masking.
//! - Every value is untrusted: the app shows it as text and marks it as the agent's.
//! - The layer names no module and no technology. A module brings its words in its registration.
//!
//! Nothing is stored beyond the process, so an unknown request may well have run. A lock of the
//! vault drops every result, and the end of a session its own.
//!
//! # To add a module
//!
//! 1. Write `core/crates/hostd/src/services/<module>/ui.rs`: a type that implements [`UiModule`].
//!    The module id is lower snake case; a screen id is `module.screen`.
//! 2. `screens`: one [`Screen`] each. List every field an agent may fill, with its [`Kind`]. Give
//!    it [`Role::Endpoint`] when it decides where a stored secret is sent or as whom, and
//!    [`Role::TrustAnchor`] when it decides what is trusted. A stored secret is chosen by name with
//!    [`Kind::SecretRef`], an `Endpoint` too: it changes as whom. Name in `user_only` what only
//!    the user fills. Say `needs_vault` when `resolve` reads protected data. A `view` is a part of
//!    an item the app can show first: an open that gives one names the item too. The app gets it,
//!    `resolve` and `check` are not told, and a prefill names none. A screen that reads far away
//!    when it opens needs a `target`, so that `resolve` can answer [`Load::OnClick`].
//! 3. `resolve`, if the screen has `target` keys: look the item up in [`At::workspace`] and answer
//!    [`Found`]: its saved values, [`Load`] and its canonical target, which has the screen's keys
//!    by the rules of a sent one. Any other target fails the request.
//! 4. `check`, if the kinds are not enough: call the validators your save uses, never a copy of
//!    them, and look up [`Kind::Ref`] fields here, comparing [`normalized`] names. A value arrives as [`Value::Int`] for `Int`,
//!    [`Value::Bool`] for `Bool`, [`Value::List`] for `List` and [`Value::Text`] for every other
//!    kind. For a bad entry of a list answer [`Invalid::Field`] with the list's name.
//! 5. Register in `services/mod.rs`, one line: `ui.register(<module>::ui_module(..))?;`. A module
//!    that breaks a registration rule registers nothing, and the host does not start.
//! 6. In the app, write the adapter that puts the values of an event into your form, and add the
//!    screen ids to what `Watch` sends.
//! 7. Test your screen: an unknown field, a value your save refuses, a target of another
//!    workspace. Put it in `hostd/src/services/<module>/tests/ui.rs`, as registered modules do.
//! 8. If a tool of yours makes more data than an agent should read: take [`Service::mark`] before
//!    you read the data (none: read nothing), encode your own message, keep it with
//!    [`Service::put_result`] and that mark (not inside `Vault::with_unlocked`: it asks the vault
//!    itself), and answer the agent the `screen` and the `result_id`, with at most a short masked
//!    part of the data. Your tool and your RPC get the service from the host's `ui.service`,
//!    handed to the module's routes in `services/mod.rs`. The app reads the result with an RPC of
//!    yours: for the app client alone, with the workspace taken from the request, answering
//!    [`Service::result`]. The oldest results make room, at most [`MAX_SESSION_RESULTS`] of a
//!    session and [`MAX_MODULE_RESULT_BYTES`] of a module.
//! 9. If the user may be asked to run something of yours: `actions`, each on one of your screens
//!    with its target and fields; `effect`, whether this content only reads; `describe`, one
//!    sentence for the user. Your RPC that takes the `request_id` is for the app client alone: the
//!    agent knows the id. It runs your own save rules first, as [`Service::start`] does not check
//!    the content, and then claims with it before anything runs. [`Started::draft`] holds every
//!    field that will run, in the kinds [`UiModule::check`] gets, without a default the user did
//!    not touch that has no saved value, and without a `user_only` field. A saved value the user
//!    cleared is there, blank. [`Started::user_filled`] names the `user_only` fields the user
//!    filled. Run what the handle gives back,
//!    [`Running::target`] and [`Running::draft`], so that what runs is what was judged, and report
//!    on it. Declare the counts and fields of your [`Outcome`]; anything else is left out. Work
//!    that may never end is done once it has started: say so in its outcome. Your service gets
//!    `ui.service` as in step 8. Test another workspace, Plan mode, a dropped handle and content
//!    the user changed.
//!
//! You change nothing else: not this crate, the tools or the proto. If you have to, the layer is
//! missing something: change its design first.
//!
//! # What the app does
//!
//! - `UiActionsService.Watch` with the workspace it shows and the screen ids it can draw; an event
//!   past its expiry is dropped.
//! - It compares the event's vault incarnation and revision with the status it holds, as the vault
//!   may have locked since the event was handed over. An empty incarnation is a host without these
//!   fields: it takes the event. Another incarnation, or the same with a lower revision: it drops
//!   the event. A higher revision: it reads the status first, then decides. The same pair: it takes
//!   the event.
//! - It applies a draft to the saved item as it reads it now, or to an empty form, never over an
//!   earlier draft: each draft is checked against the saved item alone, so two that are fine apart
//!   can be wrong together. After the fill it judges again every rule that depends on several
//!   fields.
//! - It takes no keyboard focus, and shows whose request it is, with a Dismiss.
//! - It marks each field the agent filled until the user edits it, and shows invisible characters.
//! - It asks before it fills a form with unsaved edits, or a saved item with
//!   `opened_by_session` false. On "no" it calls `MuteUISession` with the event's screen and target.
//! - When a field with a role differs from the saved value it says so, and on save drops the
//!   stored secret unless the user types a new one.
//! - With `load` `on_click` it reads nothing until the user clicks.
//! - With a `result_id` it reads that result, with the module's own RPC, and nothing else by
//!   itself. One that is gone by then is shown as gone.
//! - A card of an action opens its screen with `GetRequest`. Before the user starts it shows what
//!   the agent will learn, and it sends the module's call the `request_id` and the names of the
//!   `user_only` fields the user filled.
//! - That call holds every field of the form: a saved value the user cleared is sent blank, and a
//!   default the user did not touch and that has no saved value is left out, in an entry of a list
//!   too: only the app knows which it is, and what is sent is told as the user's change.
//!
//! # Limits
//!
//! The constants below. A module chooses `max_bytes` per field and per target key.
//!
//! # Example
//!
//! ```
//! use std::sync::Arc;
//! use std::task::{Context, Poll, Waker};
//!
//! use fugue_platform::errcode::Error;
//! use fugue_uiactions::{
//!     Action, Answer, At, Draft, Effect, Field, FieldLife, Found, Invalid, Kind, Load, NewResult, Outcome, Registry, Role, Saved,
//!     Screen, Service, Started, Target, TargetError, UiModule, Value,
//! };
//!
//! struct Example;
//!
//! impl Example {
//!     /// Your own store: what is saved under this name, if the workspace sees it.
//!     fn title_of(&self, workspace: &str, folder: &str, id: &str) -> Option<String> {
//!         (workspace == "w1" && folder == "a" && id == "7").then(|| "First".to_string())
//!     }
//! }
//!
//! impl UiModule for Example {
//!     fn id(&self) -> &'static str {
//!         "example"
//!     }
//!
//!     fn screens(&self) -> Vec<Screen> {
//!         let step = vec![Field::new("command", "Command", Kind::Text)];
//!         let editor = Screen::new("example.editor", "Example")
//!             .target("folder", 64)
//!             .target("id", 64)
//!             .view("history")
//!             .field(Field::new("title", "Title", Kind::Text).max_bytes(100))
//!             .field(Field::new("address", "Address", Kind::HostName).role(Role::Endpoint))
//!             .field(Field::new("retries", "Retries", Kind::Int { min: 0, max: 5 }))
//!             .field(Field::new("dry_run", "Dry run", Kind::Bool))
//!             .field(Field::new("key", "Stored key", Kind::SecretRef).role(Role::Endpoint))
//!             .field(Field::new("steps", "Steps", Kind::List(step)))
//!             .user_only("passphrase");
//!         vec![editor, Screen::new("example.list", "Examples")]
//!     }
//!
//!     fn actions(&self) -> Vec<Action> {
//!         vec![Action::new("example.send", "Send", "example.editor").count("sent").field("state", FieldLife::Changes)]
//!     }
//!
//!     fn effect(&self, _action: &str, _target: &Target, draft: &Draft) -> Effect {
//!         // A dry run reads; anything else changes.
//!         match draft.get("dry_run") {
//!             Some(Value::Bool(true)) => Effect::Read,
//!             _ => Effect::Change,
//!         }
//!     }
//!
//!     fn resolve<'a>(&'a self, at: At<'a>, target: &'a Target) -> Answer<'a, Result<Found, TargetError>> {
//!         Box::pin(async move {
//!             let key = |name| target.get(name).unwrap_or_default();
//!             let title = self.title_of(at.workspace, key("folder"), key("id")).ok_or(TargetError::NotVisible)?;
//!             let saved = Saved::from([("title".to_string(), Value::Text(title))]);
//!             Ok(Found { target: target.clone(), saved, load: Load::Auto })
//!         })
//!     }
//!
//!     fn check<'a>(&'a self, _at: At<'a>, draft: &'a Draft, _saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
//!         Box::pin(async move {
//!             match draft.get("title").and_then(Value::as_text) {
//!                 Some(title) if title.starts_with('-') => Err(Invalid::Field("title")),
//!                 _ => Ok(()),
//!             }
//!         })
//!     }
//! }
//!
//! // In a tool of yours: the mark first, then the read. Answer the agent the `screen` and the
//! // `result_id`, never the kept content.
//! fn keep(service: &Service, session: &str, workspace: &str) -> Option<(&'static str, String)> {
//!     let mark = service.mark(session)?;
//!     let content = b"your own message, made of what you read now".to_vec();
//!     let target = Target::default().with("folder", "a").with("id", "7");
//!     let (session_id, workspace_id, screen) = (session.to_string(), workspace.to_string(), "example.editor");
//!     let made = NewResult { mark, session_id, workspace_id, screen, target, content };
//!     Some((screen, service.put_result(made).ok()?))
//! }
//!
//! // In your RPC for the app client alone: the workspace is the request's.
//! fn read(service: &Service, workspace: &str, result_id: &str) -> Option<Arc<[u8]>> {
//!     service.result("example", workspace, result_id)
//! }
//!
//! /// Your RPC for the app client alone, once your own save rules took the content.
//! async fn send(ui: &Service, request_id: &str, workspace: &str, target: Target, draft: Draft) -> Result<(), Error> {
//!     let started = Started { action: "example.send", workspace, target, draft, user_filled: Vec::new() };
//!     let running = ui.start(request_id, started).await?;
//!     running.progress("3 of 10");
//!     // Run what the handle gives back: it is what was judged.
//!     let sent = i64::from(!running.target().is_empty() && !running.draft().is_empty());
//!     // Dropped before this, the request ends as `outcome_unknown`.
//!     let done = running.finish(Outcome::ok().count("sent", sent).field("state", "open"));
//!     done.update("state", "kept");
//!     Ok(())
//! }
//!
//! // For this example alone: every answer here is ready at once.
//! fn now<T>(mut answer: Answer<'_, T>) -> T {
//!     let Poll::Ready(value) = answer.as_mut().poll(&mut Context::from_waker(Waker::noop())) else { panic!("not ready") };
//!     value
//! }
//!
//! let registry = Registry::default();
//! registry.register(Arc::new(Example))?;
//! assert_eq!(registry.modules()[0].screens.len(), 2);
//! assert_eq!(registry.modules()[0].actions.len(), 1);
//!
//! let at = At { screen: "example.editor", workspace: "w1" };
//! let target = Target::default().with("folder", "a").with("id", "7");
//! assert!(now(Example.resolve(at, &target)).is_ok_and(|found| found.target == target));
//! let draft = Draft::from([("title".to_string(), Value::Text("-x".to_string()))]);
//! assert!(matches!(now(Example.check(at, &draft, &Saved::new())), Err(Invalid::Field("title"))));
//! assert_eq!(Example.effect("example.send", &target, &draft), Effect::Change);
//! # Ok::<(), Error>(())
//! ```

mod action;
mod ask;
mod draft;
mod edited;
mod frame;
mod module;
mod ports;
mod registry;
mod reply;
mod requests;
mod results;
mod rules;
mod screen;
mod service;
mod start;
mod state;
mod text;
mod value;

pub use action::{Action, Effect, FieldLife, Outcome};
pub use ask::Report;
pub use module::{Answer, At, Found, Invalid, Load, TargetError, UiModule};
pub use ports::{ActionAudit, Ask, AskedAction, AuditEntry, Delivery, Filled, Ports, SessionInfo, UiEvent, Verb};
pub use registry::{ModuleScreens, Registry};
pub use reply::{Code, Refusal, Status};
pub use requests::{End, RequestState, Wait};
pub use results::{Mark, NewResult, Results};
pub use rules::normalized;
pub use screen::{Field, Kind, Role, Screen, TargetKey};
pub use service::Service;
pub use start::{Done, Running, Started};
pub use value::{Draft, Entry, Saved, Target, Value};

use std::time::Duration;

/// The opens and prefills a session may make in one [`RATE_WINDOW`].
pub const SESSION_LIMIT: usize = 10;
/// And a workspace.
pub const WORKSPACE_LIMIT: usize = 20;
/// The sliding window of both.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// How long a declined draft silences a screen and target for a session.
pub const MUTE_DURATION: Duration = Duration::from_secs(10 * 60);
/// How long a session's open of a screen and target counts as its own.
pub const OPENED_WINDOW: Duration = Duration::from_secs(10 * 60);
/// How long a published event stays valid.
pub const REQUEST_TTL: Duration = Duration::from_secs(30);
/// The values of one draft, without its multiline fields.
pub const MAX_DRAFT_BYTES: usize = 8 << 10;
/// The multiline fields of one draft, together.
pub const MAX_MULTILINE_BYTES: usize = 64 << 10;
/// The fields of one screen, and of one draft.
pub const MAX_DRAFT_FIELDS: usize = 32;
/// The entries of a list field.
pub const MAX_ENTRIES: usize = 100;
/// The attributes of an entry.
pub const MAX_ATTRIBUTES: usize = 8;
/// `max_bytes` of a field that declares none; a multiline one has [`MAX_MULTILINE_BYTES`] and a
/// list [`MAX_DRAFT_BYTES`].
pub const DEFAULT_FIELD_BYTES: usize = 1 << 10;
/// The values of one target, together.
pub const MAX_TARGET_BYTES: usize = 2 << 10;
/// How long a request waits for the user to start it, and one call waits for its end.
pub const WAIT_LIFETIME: Duration = Duration::from_secs(30 * 60);
/// The requests of a session that run at once.
pub const MAX_RUNNING: usize = 4;
/// The finished requests kept of a session; the oldest goes first.
pub const MAX_FINISHED: usize = 20;
/// An outcome as the agent reads it.
pub const MAX_OUTCOME_BYTES: usize = 4 << 10;
/// The counts an action declares, and the name of one. They are never cut, so that with the
/// longest message they stay within [`MAX_OUTCOME_BYTES`].
pub const MAX_COUNTS: usize = 12;
pub const MAX_COUNT_NAME_BYTES: usize = 32;
/// What the user changed, as the agent reads it.
pub const MAX_EDITED_BYTES: usize = 16 << 10;
/// The line of progress of a running request.
pub const MAX_PROGRESS_BYTES: usize = 200;
/// The steps of an outcome that are kept; more are only counted.
pub const MAX_STEPS: usize = 256;
/// A line of progress or a text of an outcome that is kept. A longer one is left out whole.
pub const MAX_TEXT_BYTES: usize = 64 << 10;
/// What a module says of one request.
const MAX_DESCRIPTION_BYTES: usize = 2 << 10;
/// One answer of the screen listing.
pub const MAX_LIST_BYTES: usize = 32 << 10;
/// The results of one module kept for one session.
pub const MAX_SESSION_RESULTS: usize = 20;
/// The bytes of one module's results, and so of the largest result.
pub const MAX_MODULE_RESULT_BYTES: usize = 16 << 20;
/// The bytes of all results.
pub const MAX_HOST_RESULT_BYTES: usize = 64 << 20;
/// The longest session label, in characters.
const MAX_LABEL_CHARS: usize = 40;

#[cfg(test)]
mod tests;
