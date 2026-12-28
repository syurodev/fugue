//! `SendWaitingNow`: a message that waits for the running turn is to reach the model now (ADR 0018). It runs beside
//! the actor, so that it does not wait behind a send, and it is not a stop: it marks nothing and cancels nothing.
//! What the vendor makes of it shows in its own frames.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_rpc::{CallContext, RpcResult, RpcRouter};
use fugue_transcript::MESSAGE_WAITING;
use fugue_vault::State as VaultState;
use fugue_vendor_contract::{turn_not_running, TurnRef};
use fugue_vendorstore::{refusal_of, Refusal};

use super::actor::{Actor, Fault};
use super::failure::{self, public, Failed};
use super::live::Live;
use super::ops::{still_running, Done};
use super::rpc::{answered, logged, SERVICE};
use super::VendorSessions;
use crate::errors::rpc_error;
use crate::services::Core;
use crate::state::{ClientKind, HostState};

/// Longer than the adapter waits for the vendor's answer.
const LIMIT: Duration = Duration::from_secs(12);

/// Only the app acts for the person who sent the message: every other kind of client is refused.
fn app_only(state: &HostState, ctx: &CallContext) -> RpcResult<()> {
    let conn = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    match state.require_leased(conn)? {
        ClientKind::App => Ok(()),
        _ => Err(rpc_error(&Error::new(Code::PermissionDenied, "only the app client may send a waiting message now"))),
    }
}

pub(super) fn route(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcRouter {
    let (state, shared) = (Arc::clone(&core.state), Arc::clone(service));
    router.route_unary(SERVICE, "SendWaitingNow", move |ctx, req: pb::SendWaitingNowRequest| {
        let (state, s) = (Arc::clone(&state), Arc::clone(&shared));
        async move {
            app_only(&state, &ctx)?;
            let (ids, caller) = (logged("session_id", &req.session_id), Arc::clone(&s));
            answered(state, caller, ctx, "send_now", ids, async move {
                s.send_now_command(&req.command_id, &req.session_id, &req.item_id).await?;
                Ok(pb::SendWaitingNowResponse::default())
            })
            .await
        }
    })
}

/// What Send now reads and keeps of a running session.
#[derive(Default)]
pub(super) struct Hurry {
    /// The messages that wait, as the actor last noted them: the vendor's token and the item.
    waiting: Mutex<Vec<(String, String)>>,
    /// The items a request is out for.
    asking: Mutex<HashSet<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The one request that is out for an item.
struct Asking<'a>(&'a Hurry, &'a str);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        lock(&self.0.asking).remove(self.1);
    }
}

impl Hurry {
    pub(super) fn note(&self, waiting: &[(String, String)]) {
        waiting.clone_into(&mut lock(&self.waiting));
    }

    fn token(&self, item: &str) -> Option<String> {
        lock(&self.waiting).iter().find(|(_, id)| id == item).map(|(token, _)| token.clone())
    }

    /// `None` while a request for `item` is already out.
    fn ask<'a>(&'a self, item: &'a str) -> Option<Asking<'a>> {
        lock(&self.asking).insert(item.to_owned()).then(|| Asking(self, item))
    }
}

impl Live {
    /// Whether this process offers to take a waiting message at once.
    pub(super) fn offers_send_now(&self) -> bool {
        self.session.controls().is_some_and(|controls| controls.offers_send_now())
    }
}

impl Actor {
    /// The vendor says only with its `system/init` what it offers, so the clients are told to read the composer
    /// again when that changes.
    pub(super) async fn sync_send_now(&mut self) -> Result<(), Fault> {
        let offered = self.live.offers_send_now();
        if std::mem::replace(&mut self.send_now_offered, offered) == offered {
            return Ok(());
        }
        self.append(Self::state_event(self.state)).await
    }
}

impl VendorSessions {
    pub(super) async fn send_now_command(self: &Arc<Self>, command_id: &str, session: &str, item: &str) -> Result<(), Failed> {
        self.capable(session, |caps| caps.steer).await?;
        let (service, id, item_id) = (Arc::clone(self), session.to_owned(), item.to_owned());
        let work = async move { service.send_waiting_now(&id, &item_id).await.map(|()| Done::Nothing) };
        let done = self.commands.run(command_id, &["send_waiting_now", session, item], LIMIT, work).await?;
        done.map(drop).ok_or_else(still_running)
    }

    async fn send_waiting_now(&self, session: &str, item: &str) -> Result<(), Failed> {
        if !self.unlocked() {
            return Err(failure::vault_locked());
        }
        let live = self.live(session).ok_or_else(failure::not_live)?;
        let controls = self.controls(&live)?;
        // The actor stores what became of a message before it drops its token: the store is asked too.
        let Some(token) = live.hurry.token(item) else { return self.taken_meanwhile(session, item).await };
        let stored = self.transcripts.records().stored_item(session, item).await;
        if !stored.is_ok_and(|stored| stored.metadata.status == MESSAGE_WAITING) {
            return self.taken_meanwhile(session, item).await;
        }
        let turn = TurnRef { id: live.unstopped_turn()? };
        if !controls.offers_send_now() {
            return Err(Failed::user(Code::VendorUnsupported, failure::SEND_NOW_NOT_OFFERED));
        }
        // A second press while the first is out asks nothing more.
        let Some(_asking) = live.hurry.ask(item) else { return Ok(()) };
        // A Stop or a vault lock that comes while the request waits for the writer wins.
        let (asking, vault, stopping) = (Arc::clone(&live), self.vault.clone(), turn.id.clone());
        let admit =
            Box::new(move || vault.snapshot().state == VaultState::Unlocked && asking.unstopped_turn().is_ok_and(|turn| turn == stopping));
        match controls.send_now(&turn, &token, admit).await {
            Ok(_) => Ok(()),
            // Nothing was written: the turn ended or was stopped in between, or the writer was never free.
            Err(err) if err.to_string() == turn_not_running().to_string() => Err(failure::turn_not_active()),
            Err(err) => {
                let failed = self.control_failed("send_now", session, &err);
                match err.code() {
                    Code::FailedPrecondition => Err(Failed::user(Code::VendorSessionState, failure::SEND_NOW_REFUSED)),
                    _ => Err(failed),
                }
            }
        }
    }

    /// The item is not one that waits. A message the vendor has taken meanwhile is no error.
    async fn taken_meanwhile(&self, session: &str, item: &str) -> Result<(), Failed> {
        let gone = || Failed::user(Code::VendorSessionState, failure::NOT_WAITING);
        match self.transcripts.records().stored_item(session, item).await {
            Ok(stored) if stored.kind == "user_message" && stored.metadata.status.is_empty() => Ok(()),
            Ok(_) => Err(gone()),
            Err(err) if refusal_of(&err) == Some(Refusal::ItemNotFound) => Err(gone()),
            Err(err) => Err(public(&err)),
        }
    }
}
