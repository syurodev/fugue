//! The checks of one open or prefill, in order: the first refusal wins. Nothing partial is ever
//! sent.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code as ErrorCode, Error};
use fugue_platform::ids::IdGenerator;

use crate::draft::{is_clean, is_secret_name, normalize, type_allows, DraftValue};
use crate::registry::{Field, FieldType, ItemError, Registry, ResolveError, Screen};
use crate::report::{refused, refused_field, AuditEntry, Code, FieldView, Kind, Ports, Refusal, Reply, Request, ScreenView};
use crate::report::{SessionInfo, Status};
use crate::state::State;
use crate::{Snapshot, MAX_DRAFT_BYTES, MAX_DRAFT_FIELDS, MAX_ITEM_ID_BYTES, MAX_LABEL_CHARS, REQUEST_TTL};

/// Validates, limits, audits and delivers the open and prefill requests. It holds only memory
/// and starts no task.
pub struct Service {
    ports: Arc<dyn Ports>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    registry: Registry,
    state: Mutex<State>,
}

/// One request while it is handled.
struct Attempt<'a> {
    kind: Kind,
    session_id: &'a str,
    info: SessionInfo,
    screen: &'a str,
    item_id: String,
    draft: BTreeMap<String, DraftValue>,
    fields: Vec<String>,
    malformed: bool,
}

impl Service {
    pub fn new(ports: Arc<dyn Ports>, clock: Arc<dyn Clock>, ids: Arc<dyn IdGenerator>) -> Self {
        Self { ports, clock, ids, registry: Registry::default(), state: Mutex::default() }
    }

    /// Where the modules register their screens.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The registry's metadata. It reads no item.
    pub fn list_screens(&self) -> Vec<ScreenView> {
        self.registry
            .screens()
            .iter()
            .map(|screen| ScreenView {
                id: screen.id.clone(),
                title: screen.title.clone(),
                item_kind: screen.item_kind.clone(),
                fields: screen
                    .fields
                    .iter()
                    .map(|f| FieldView { name: f.name.clone(), kind: f.kind, max_bytes: f.max_bytes, values: f.values.clone() })
                    .collect(),
            })
            .collect()
    }

    /// Asks a window to open a screen, on an item when `item_id` is set.
    pub fn open(&self, session_id: &str, screen: &str, item_id: &str) -> Result<Reply, Refusal> {
        self.handle(Kind::Open, session_id, screen, item_id, BTreeMap::new(), false)
    }

    /// Asks a window to open a screen and fill it with a draft.
    pub fn prefill(&self, session_id: &str, screen: &str, draft: BTreeMap<String, DraftValue>) -> Result<Reply, Refusal> {
        self.handle(Kind::Prefill, session_id, screen, "", draft, false)
    }

    /// Counts and refuses a request whose arguments did not parse.
    pub fn malformed(&self, session_id: &str, kind: Kind) -> Refusal {
        match self.handle(kind, session_id, "", "", BTreeMap::new(), true) {
            Err(refusal) => refusal,
            Ok(_) => refused(Code::InvalidValue),
        }
    }

    /// Silences a screen for a session. The caller has checked that the app asks.
    pub fn mute(&self, session_id: &str, screen: &str) -> Result<(), Error> {
        if self.registry.lookup(screen).is_none() {
            return Err(Error::new(ErrorCode::InvalidArgument, "the screen is not registered"));
        }
        self.ports.session(session_id)?;
        let now = self.clock.now();
        self.state().mute(now, session_id, screen);
        Ok(())
    }

    fn handle(
        &self,
        kind: Kind,
        session_id: &str,
        screen: &str,
        item_id: &str,
        draft: BTreeMap<String, DraftValue>,
        malformed: bool,
    ) -> Result<Reply, Refusal> {
        let mut info = self.ports.session(session_id).map_err(Refusal::Failed)?;
        info.label = info.label.chars().filter(|c| is_clean(c.encode_utf8(&mut [0; 4]))).take(MAX_LABEL_CHARS).collect();
        let workspace_id = info.workspace_id.clone();
        let item_id = item_id.to_string();
        let mut attempt = Attempt { kind, session_id, info, screen, item_id, draft, fields: Vec::new(), malformed };
        let outcome = self.run(&mut attempt);
        self.ports.audit(AuditEntry {
            session_id: session_id.to_string(),
            workspace_id,
            screen: if self.registry.lookup(screen).is_some() { screen.to_string() } else { String::new() },
            kind,
            fields: attempt.fields,
            result: match &outcome {
                Ok(reply) => reply.status.as_str(),
                Err(Refusal::Rule { code, .. }) => code.as_str(),
                Err(Refusal::Failed(_)) => "failed",
            },
            at: self.clock.now(),
        });
        outcome
    }

    fn run(&self, a: &mut Attempt<'_>) -> Result<Reply, Refusal> {
        let now = self.clock.now();
        if let Err(wait) = self.state().admit(now, a.session_id, &a.info.workspace_id) {
            let retry_after = Duration::from_secs((wait + Duration::from_millis(500)).as_secs());
            return Err(Refusal::Rule { code: Code::RateLimited, field: String::new(), retry_after });
        }
        if a.malformed {
            return Err(refused(Code::InvalidValue));
        }
        let screen = self.registry.lookup(a.screen).ok_or_else(|| refused(Code::UnknownScreen))?;
        if self.state().muted(now, a.session_id, &screen.id) {
            return Ok(Reply { status: Status::Declined, request_id: String::new() });
        }
        // With the vault locked the known secrets cannot be checked: no value may pass.
        let filling = a.kind == Kind::Prefill && !a.draft.is_empty();
        if (screen.needs_vault || filling) && self.ports.vault_locked() {
            return Err(refused(Code::VaultLocked));
        }
        let saved = self.check_item(a, &screen)?;
        let draft = self.check_draft(a, &screen, &saved)?;
        self.deliver(a, &screen, draft)
    }

    /// The item an open names, or the one this session last opened on the screen for a prefill.
    fn check_item(&self, a: &mut Attempt<'_>, screen: &Screen) -> Result<Snapshot, Refusal> {
        // Read here: asking the vault may have taken a while.
        let now = self.clock.now();
        if a.kind == Kind::Prefill {
            a.item_id = self.state().last_opened(now, a.session_id, &screen.id);
        } else {
            // A failed open leaves no earlier item behind for a later prefill.
            self.state().remember(now, a.session_id, &screen.id, "");
        }
        if a.item_id.is_empty() {
            return Ok(Snapshot::new());
        }
        if a.item_id.len() > MAX_ITEM_ID_BYTES {
            return Err(refused(Code::TooLarge));
        }
        let item = screen.item.as_ref().filter(|_| !screen.item_kind.is_empty() && is_clean(&a.item_id));
        let item = item.ok_or_else(|| refused(Code::InvalidValue))?;
        let saved = item(&a.info.workspace_id, &a.item_id).map_err(|err| match err {
            ItemError::NotVisible => refused(Code::ItemNotVisible),
            ItemError::Failed(err) => Refusal::Failed(Error::wrap(ErrorCode::Internal, "read the saved item", err)),
        })?;
        if a.kind == Kind::Open {
            self.state().remember(now, a.session_id, &screen.id, &a.item_id);
        }
        Ok(saved)
    }

    /// Every value of a prefill, cleaned. Names are checked before values, and one bad field
    /// refuses the draft.
    fn check_draft(&self, a: &mut Attempt<'_>, screen: &Screen, saved: &Snapshot) -> Result<BTreeMap<String, String>, Refusal> {
        let mut cleaned = BTreeMap::new();
        if a.kind != Kind::Prefill {
            return Ok(cleaned);
        }
        let total: usize = a.draft.values().map(DraftValue::size).sum();
        if a.draft.len() > MAX_DRAFT_FIELDS || total > MAX_DRAFT_BYTES {
            return Err(refused(Code::TooLarge));
        }
        let mut fields = Vec::with_capacity(a.draft.len());
        for (name, value) in &a.draft {
            // Checked again here, so a screen that slipped past registration opens no way for
            // a secret.
            if is_secret_name(name) {
                return Err(refused(Code::SecretField));
            }
            let field = screen.fields.iter().find(|field| field.name == *name).ok_or_else(|| refused(Code::UnknownField))?;
            fields.push((field, value));
        }
        a.fields = a.draft.keys().cloned().collect();
        for (field, value) in fields {
            cleaned.insert(field.name.clone(), self.check_field(&a.info.workspace_id, field, value)?);
        }
        if let Some(check) = &screen.draft_check {
            check(&cleaned, saved).map_err(|field| refused_field(Code::InvalidValue, field.as_deref().unwrap_or_default()))?;
        }
        Ok(cleaned)
    }

    fn check_field(&self, workspace_id: &str, field: &Field, raw: &DraftValue) -> Result<String, Refusal> {
        let invalid = || refused_field(Code::InvalidValue, &field.name);
        let (value, sent) = normalize(field, raw).ok_or_else(invalid)?;
        // As sent and as normalised, so that normalisation cannot hide a secret.
        for text in [&value, &sent] {
            if self.ports.holds_secret(text).map_err(Refusal::Failed)? {
                return Err(refused_field(Code::SecretField, &field.name));
            }
        }
        if value.len() > field.max_bytes {
            return Err(refused_field(Code::TooLarge, &field.name));
        }
        if !type_allows(field, &value) || field.validate.as_ref().is_some_and(|validate| !validate(&value)) {
            return Err(invalid());
        }
        if field.kind == FieldType::Ref {
            let resolve = field.resolve.as_ref().ok_or_else(invalid)?;
            resolve(workspace_id, &value).map_err(|err| match err {
                ResolveError::NotResolved => invalid(),
                ResolveError::Failed(err) => Refusal::Failed(err),
            })?;
        }
        Ok(value)
    }

    fn deliver(&self, a: &Attempt<'_>, screen: &Screen, draft: BTreeMap<String, String>) -> Result<Reply, Refusal> {
        let failed = |context, err| Refusal::Failed(Error::wrap(ErrorCode::Internal, context, err));
        let request_id =
            self.ids.new_id().map_err(|err| Refusal::Failed(Error::wrap(ErrorCode::Internal, "allocate a request id", err)))?;
        let request = Request {
            kind: a.kind,
            screen: screen.id.clone(),
            item_id: a.item_id.clone(),
            draft,
            session_id: a.session_id.to_string(),
            session_label: a.info.label.clone(),
            request_id: request_id.clone(),
            expires_at: self.clock.now() + REQUEST_TTL,
        };
        let windows = self.ports.publish(&a.info.workspace_id, &request).map_err(|err| failed("publish the ui request", err))?;
        Ok(match windows {
            0 => Reply { status: Status::NoWindow, request_id: String::new() },
            _ => Reply { status: Status::Delivered, request_id },
        })
    }
}
