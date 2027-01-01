//! Starting a session and resuming a stopped one: the working directory, the spec, the spawn and
//! the hand-over to the session's actor. The port of `vendor_sessions.go`,
//! `vendor_sessions_start.go`, `vendor_resume.go` and the service half of them.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{Item, Metadata};
use fugue_vendor_contract::{CloseReason, Events, Session, Spawned, Spawning, StartSpec};
use fugue_vendorstore::Session as Record;

use super::actor::Actor;
use super::closing::Resuming;
use super::failure::{self, public, safe, state_refused, unread, vault_locked, Failed};
use super::finish::tree_gone;
use super::live::{Command, Live};
use super::recover::StopState;
use super::view::View;
use super::{Registry, VendorSessions};
use crate::config::LogLevel;
use crate::services::sessiontools::TokenGrant;

pub(super) const CLAUDE: &str = "claude";
/// The account and the role of a session this host starts.
const DEFAULT_ACCOUNT: &str = "default";
pub(crate) const ROLE: &str = "assistant";
/// The longest an adapter may take to start; its own handshake budget is shorter.
pub(super) const SPAWN_LIMIT: Duration = Duration::from_secs(35);
/// The stored subagents a resume hands the adapter.
const RESUME_SUBAGENTS: usize = 128;

/// The profile values a client may choose.
#[derive(Debug, Clone, Default)]
pub(super) struct Profile {
    pub(super) model: String,
    pub(super) effort: String,
    pub(super) resume_session_id: String,
    pub(super) permission_mode: String,
}

/// Why the actor is started.
pub(super) enum Launch {
    Create,
    Resume { resuming: Resuming, leftover: bool, stored_turns: HashSet<String> },
}

impl Profile {
    /// Refuses a value the vendor's command line would not take, before anything spawns.
    pub(super) fn validate(&self) -> Result<(), Failed> {
        let spec = StartSpec {
            model: self.model.clone(),
            effort: self.effort.clone(),
            resume_session_id: self.resume_session_id.clone(),
            permission_mode: self.permission_mode.clone(),
            ..StartSpec::default()
        };
        fugue_claude::session_argv(std::path::Path::new(CLAUDE), &spec).map(drop).map_err(|err| match err.code() {
            Code::VendorInvalidMode => Failed::keep(&err),
            _ => Failed::new(Code::VendorInvalidProfile, "a session profile value is not allowed"),
        })
    }
}

impl VendorSessions {
    /// The directory a session starts in and the name of its root.
    async fn directory(&self, workspace: &str, root: &str) -> Result<(PathBuf, String), Failed> {
        if self.vault.snapshot().state != fugue_vault::State::Unlocked {
            return Err(vault_locked());
        }
        let selected = Arc::clone(&self.workspaces).directory(workspace.to_owned(), root.to_owned()).await;
        selected.map_err(|err| unread(&err))
    }

    pub(super) async fn start(self: &Arc<Self>, workspace: &str, root: &str, profile: Profile) -> Result<View, Failed> {
        let (cwd, root) = self.directory(workspace, root).await?;
        let id = self.ids.new_id().map_err(|_| Failed::new(Code::Internal, "allocate a vendor session identity"))?;
        // Read once, as the session starts: a list reads no file.
        let checkout = Arc::clone(&self.workspaces).checkout(workspace.to_owned(), cwd.clone()).await;
        let info = Record {
            branch: checkout.branch,
            worktree_path: checkout.worktree,
            id: id.clone(),
            vendor: CLAUDE.to_owned(),
            account_id: DEFAULT_ACCOUNT.to_owned(),
            role: ROLE.to_owned(),
            workspace_id: workspace.to_owned(),
            workspace_root: root,
            ..Record::default()
        };
        let spec = StartSpec {
            session_id: id.clone(),
            cwd,
            model: profile.model,
            effort: profile.effort,
            resume_session_id: profile.resume_session_id,
            permission_mode: profile.permission_mode,
            ..StartSpec::default()
        };
        self.launch(info, spec, Launch::Create).await?;
        self.view(&id).await
    }

    /// The record of a resume request, whose workspace root must be the one the session was
    /// created in: a session never moves.
    pub(super) async fn bound(&self, session: &str, workspace: &str, root: &str) -> Result<Record, Failed> {
        let info = self.transcripts.records().snapshot(session).await.map_err(|err| public(&err))?;
        let mismatch = info.workspace_id.is_empty()
            || (!workspace.is_empty() && workspace != info.workspace_id)
            || (!root.is_empty() && root != info.workspace_root);
        if mismatch {
            return Err(Failed::new(Code::VendorWorkspaceMismatch, "the session is bound to the workspace root it was created in"));
        }
        Ok(info)
    }

    /// Checks every resume condition and starts a new process on the stored handle. Only a
    /// user's Resume (`explicit`) goes on when the old tree may not be gone entirely, and then
    /// with a warning.
    pub(super) async fn resume(
        self: &Arc<Self>,
        info: Record,
        permission_mode: String,
        explicit: bool,
        resuming: Resuming,
    ) -> Result<(), Failed> {
        if self.live(&info.id).is_some() {
            return Err(Failed::new(Code::VendorSessionState, "vendor session operation failed"));
        }
        if !stopped(&info.state) {
            return Err(Failed::user(Code::VendorSessionState, failure::RESUME_NOT_STOPPED));
        }
        if info.resume_handle.is_empty() {
            return Err(Failed::user(Code::VendorSessionState, failure::RESUME_NO_HANDLE));
        }
        if info.vendor != CLAUDE {
            return Err(Failed::user(Code::VendorSessionState, failure::RESUME_NO_VENDOR));
        }
        let leftover = match self.stop_state(&info) {
            StopState::Clear => false,
            StopState::Leftover if explicit => true,
            state => return Err(self.unproved(state, &info.id)),
        };
        let (cwd, _) = self.directory(&info.workspace_id, &info.workspace_root).await.map_err(|err| {
            if err.code == Code::WorkspaceRootMissing {
                Failed::user(Code::VendorSessionState, failure::RESUME_NO_CWD)
            } else {
                err
            }
        })?;
        let mut spec = StartSpec {
            session_id: info.id.clone(),
            cwd,
            model: info.model.clone(),
            effort: info.effort.clone(),
            resume_session_id: info.resume_handle.clone(),
            has_title: !info.title_payload_id.is_empty(),
            permission_mode,
            ..StartSpec::default()
        };
        // The stored mode goes back to the vendor only when it is one Fugue may set.
        if spec.permission_mode.is_empty() && fugue_claude::validate_mode(&info.permission_mode).is_ok() {
            spec.permission_mode.clone_from(&info.permission_mode);
        }
        // Without them only the frames of a subagent resumed after this are lost.
        match self.transcripts.subagent_items(&info.id, RESUME_SUBAGENTS).await {
            Ok(items) => spec.subagents = as_settled(items),
            Err(err) => self.log(LogLevel::Warn, &format!("resume: the stored subagents could not be read code={}", err.code())),
        }
        let stored_turns = spec.subagents.iter().map(|item| item.turn_id.clone()).collect();
        self.launch(info, spec, Launch::Resume { resuming, leftover, stored_turns }).await
    }

    /// Spawns the process, installs its actor and waits until the session is recorded ready.
    async fn launch(self: &Arc<Self>, mut info: Record, mut spec: StartSpec, why: Launch) -> Result<(), Failed> {
        if self.vault.snapshot().state != fugue_vault::State::Unlocked {
            return Err(state_refused());
        }
        let _slot = self.reserve(&info).await?;
        // Asked again under the slot: a resume refused since the first check may have left a
        // process.
        if let Launch::Resume { leftover, .. } = &why {
            match self.stop_state(&info) {
                StopState::Clear => {}
                StopState::Leftover if *leftover => {}
                state => return Err(self.unproved(state, &info.id)),
            }
        }
        // Under the slot and right before the vendor is given it: the account may have changed
        // since the request. The vault may have locked while the account was checked.
        spec.home = self.account_for_launch(&info, &spec.cwd).await?;
        if self.vault.snapshot().state != fugue_vault::State::Unlocked {
            return Err(vault_locked());
        }
        // Works from here on, as the bridge attaches while the vendor still starts. Every way
        // out of here before the session is installed drops the grant and so discards it.
        let grant = match &self.bridge {
            Some(bridge) => Some(
                bridge
                    .equip(&self.tokens, &info.role, &info.workspace_id, &mut spec)
                    .map_err(|err| Failed::new(err.code(), "mint the session token"))?,
            ),
            None => None,
        };
        // After the mint: a close up to here is seen now, and a later one revokes the token and
        // is seen at the install.
        if closed_since(&self.registry(), &why) {
            return Err(closed_while_starting());
        }
        let registered = Arc::new(Mutex::new(None));
        let (owners, key, id) = (Arc::clone(&self.owners), Arc::clone(&registered), info.id.clone());
        // Held from the spawn on, not over the probe before it: a peer check waits until the
        // processes are registered.
        let spawning: Spawning = Box::new(move || {
            let held = owners.spawning(&id);
            let spawned: Spawned = Box::new(move |owner| {
                *key.lock().unwrap_or_else(PoisonError::into_inner) = Some(held.register(owner));
            });
            spawned
        });
        let started = tokio::time::timeout(SPAWN_LIMIT, self.adapter.start(&spec, spawning)).await;
        let key = *registered.lock().unwrap_or_else(PoisonError::into_inner);
        let settle = |installed| {
            if let Some(key) = key {
                self.owners.settle(key, installed);
            }
        };
        let session: Arc<dyn Session> = match started {
            Ok(Ok(session)) => Arc::from(session),
            Ok(Err(err)) => {
                settle(false);
                self.log(LogLevel::Error, &format!("vendor adapter start failed session_id={} error_code={}", info.id, err.code()));
                return Err(public(&safe(&err)));
            }
            Err(_) => {
                settle(false);
                return Err(Failed::new(Code::DeadlineExceeded, "the vendor session did not start in time"));
            }
        };
        let Some(events) = session.take_events() else {
            drop(grant);
            let _ = session.close(CloseReason::HostStop).await;
            settle(false);
            return Err(state_refused());
        };
        let identity = session.peer_owner().identity();
        info.process_pid = i64::from(identity.pid);
        info.process_start_token = identity.start_token;
        info.process_scope_unit = identity.scope_unit;
        let reported = session.permission_mode();
        match &why {
            Launch::Create => {
                "starting".clone_into(&mut info.state);
                info.resume_handle.clone_from(&spec.resume_session_id);
                info.model.clone_from(&spec.model);
                info.effort.clone_from(&spec.effort);
                info.permission_mode = reported;
            }
            Launch::Resume { .. } if !reported.is_empty() => info.permission_mode = reported,
            Launch::Resume { .. } => {}
        }
        let live = self.install(info, spec.cwd, session, events, &why, grant).await;
        // Installed before it stops being pending, so that no peer check misses it.
        settle(live.is_ok());
        let live = live?;
        let recorded = match why {
            Launch::Create => live.call(Command::Create).await,
            Launch::Resume { leftover, .. } => live.call(|reply| Command::Resume { leftover, reply }).await,
        };
        recorded.ok_or_else(failure::not_live)??;
        live.call(Command::Ready).await.ok_or_else(failure::not_live)?
    }

    pub(super) async fn install(
        self: &Arc<Self>,
        info: Record,
        cwd: PathBuf,
        session: Arc<dyn Session>,
        events: Box<dyn Events>,
        why: &Launch,
        grant: Option<TokenGrant>,
    ) -> Result<Arc<Live>, Failed> {
        let (live, commands, signals) = Live::new(&info.id, Arc::clone(&session), grant);
        let refused = {
            let mut registry = self.registry();
            if registry.closed || registry.live.contains_key(&info.id) {
                Some((CloseReason::HostStop, Failed::new(Code::Unavailable, "the vendor session cannot be attached now")))
            } else if closed_since(&registry, why) {
                // A close asked while the vendor started: it found no run to stop. Asked under
                // this lock, so that a later close finds the run.
                Some((CloseReason::UserRequest, closed_while_starting()))
            } else {
                registry.live.insert(info.id.clone(), Arc::clone(&live));
                None
            }
        };
        if let Some((reason, refused)) = refused {
            // No actor: the one who closed has recorded it, and an actor would write over that
            // with what was read before the start.
            live.revoke_token();
            if !tree_gone(&session.close(reason).await) {
                self.hold_refused(&info).await;
            }
            return Err(refused);
        }
        // A new process: what was in doubt about the previous one no longer matters.
        self.forget_doubt(&info.id);
        self.snapshots.attach(&info.id, &cwd);
        let mut actor = Actor::new(Arc::clone(self), Arc::clone(&live), info, cwd);
        if let Launch::Resume { stored_turns, .. } = why {
            // A turn the store holds must not be started again, so it counts as closed.
            actor.closed_turns.clone_from(stored_turns);
        }
        tokio::spawn(actor.supervised(commands, signals, events));
        Ok(live)
    }
}

/// Whether the session of a resume was closed since it began.
fn closed_since(registry: &Registry, why: &Launch) -> bool {
    matches!(why, Launch::Resume { resuming, .. } if resuming.closed(registry))
}

fn closed_while_starting() -> Failed {
    Failed::user(Code::VendorSessionState, failure::CLOSED_WHILE_STARTING)
}

/// The stored subagents as the resume's settle will leave them. The spec is built before the new
/// actor writes that settle, and the adapter continues from the status and revision it writes.
fn as_settled(mut items: Vec<Item>) -> Vec<Item> {
    for item in &mut items {
        if let Some(Metadata::Subagent(meta)) = &mut item.metadata {
            if matches!(meta.status.as_str(), "pending" | "running") {
                "unknown".clone_into(&mut meta.status);
                item.revision += 1;
            }
        }
    }
    items
}

/// Whether a session in `state` has no live process.
pub(super) fn stopped(state: &str) -> bool {
    matches!(state, "detached" | "closed")
}
