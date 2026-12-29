//! What one vendor observation does to the journal, the transcript and the live state, in the
//! order the Go host does it. The port of `vendor_session_observations.go`.

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_transcript::{Item, ViewKind, MESSAGE_NOT_DELIVERED};
use fugue_vendor_contract::{
    sanitize_title, Activity, Asker, FactKind, FailureClass, Init, Observation, Partial, SessionState, SlashCommand, SubagentObservation,
    TurnEnd, Update, DEFAULT_ACCOUNT_ID,
};
use fugue_vendorstore::Event;

use super::account::named;
use super::actor::{Actor, Fault, STATE_CHANGED, TURN_ENDED};
use super::finish::beside;
use super::journal::{cut_off, strip};
use super::lost::moved_message;
use crate::config::LogLevel;
use fugue_vendor_contract::WaitingReason;

/// The prefix of a turn the vendor opened by itself.
const VENDOR_TURN: &str = "vendor-";

impl Actor {
    /// Tells the session's account what was seen of its quota and its sign-in, before anything is
    /// stored, so that a storage failure loses neither. A turn that ran to its end without a
    /// refused sign-in says that the account is signed in.
    pub(super) fn observe_account(&mut self, observation: &Observation) {
        let (accounts, vendor, account) = (&self.host.accounts, &self.info.vendor, &self.info.account_id);
        if let Some(limit) = &observation.quota {
            accounts.observe_quota(vendor, account, limit);
        }
        let failure = observation.account_failure();
        accounts.observe_failure(vendor, account, failure);
        self.sign_in_refused |= failure == FailureClass::Auth;
        let Some(end) = &observation.turn_end else { return };
        if !std::mem::take(&mut self.sign_in_refused) && end.outcome == "completed" {
            accounts.observe_turn_worked(vendor, account);
        }
    }

    pub(super) fn stream(&self, partial: &Partial) {
        self.host.transcripts.stream_item(&self.info.id, &partial.item_id, 0, ViewKind::Text, partial.kind, &partial.text);
    }

    pub(super) async fn observe(&mut self, observation: Observation) -> Result<(), Fault> {
        self.observe_account(&observation);
        for line in &observation.diagnostics {
            self.log(LogLevel::Info, line);
        }
        // Before anything that can fail or ask: an ended run's card may not be answered.
        for agent_id in &observation.ended_agents {
            self.live.agent_ended(agent_id, self.host.relay.as_ref());
        }
        self.observe_activity(observation.activity, observation.subagent);
        let initial = observation.init.as_ref().map(|init| &init.slash_commands);
        self.sync_slash_commands(observation.commands.as_ref().or(initial)).await?;
        self.persist_init(observation.init.as_ref()).await?;
        if observation.init.is_some() {
            self.sync_send_now().await?;
        }
        if observation.init.as_ref().is_some_and(|init| init.on_key) && named(&self.info.account_id) != DEFAULT_ACCOUNT_ID {
            return self.refuse_key().await;
        }
        if !observation.permission_mode.is_empty() {
            self.sync_permission_mode().await?;
        }
        self.sync_title(&observation.title).await?;
        // Before the records: what the vendor says after it took a message stands after it.
        self.persist_steer(observation.steer).await?;
        if let Some(turn) = observation.own_turn {
            self.own_turn_began(&turn).await?;
        }
        self.persist_items(observation.records).await?;
        self.persist_updates(observation.updates).await?;
        // The partial is taken and dropped here: a handle kept past this observation would make
        // the adapter copy the whole live text on every delta.
        // The transcript service keeps nothing of it while the vault is locked.
        if let Some(partial) = observation.partial {
            self.stream(&partial);
        }
        if let Some(request) = observation.server_request {
            // A subagent's request opens no turn of the lead.
            if request.asker == Asker::Lead {
                self.ensure_vendor_turn(&request.turn_id).await?;
            }
            self.ask(request);
        }
        if !observation.cancelled_request_id.is_empty() {
            self.host.relay.cancel_request(&self.info.id, &observation.cancelled_request_id);
        }
        if let Some(end) = observation.turn_end {
            self.persist_turn_end(end).await?;
        }
        Ok(())
    }

    pub(super) fn observe_activity(&mut self, activity: Option<Activity>, subagent: Option<SubagentObservation>) {
        if activity.is_none() && subagent.is_none() {
            return;
        }
        if let Some(activity) = activity {
            self.activity.name = activity.name;
            self.activity.thinking_tokens = activity.thinking_tokens;
            self.activity.background_agents = activity.background_agents;
        }
        if let Some(subagent) = subagent {
            self.activity.subagent_parent_item_id = subagent.parent_item_id;
            self.activity.subagent_events = subagent.events;
        }
        self.host.activity.set(&self.info.id, self.activity.clone());
    }

    /// Remembers a command list the vendor reported and tells of it. No report so far is not an
    /// empty list: a first report of no commands is remembered too.
    async fn sync_slash_commands(&mut self, reported: Option<&Vec<SlashCommand>>) -> Result<(), Fault> {
        let Some(reported) = reported else { return Ok(()) };
        let repeated = self.slash_commands.as_ref() == Some(reported);
        let first = self.slash_commands.replace(reported.clone()).is_none();
        // Before the event that tells of it, so that a client woken by the event reads this list.
        // Also a repeated one: another session of the same root may have put its own in the place.
        let info = &self.info;
        // Only of the machine's own login, which a draft starts on: what another account is
        // offered is not shown for it.
        let own = named(&info.account_id) == DEFAULT_ACCOUNT_ID;
        let replaced =
            own && self.host.seen.put(&info.vendor, &info.workspace_id, &info.workspace_root, self.live.session.slash_commands());
        // What the session said before, or a first report of no commands, that takes no other
        // list's place is news to nobody.
        if !replaced && (repeated || (first && reported.is_empty())) {
            return Ok(());
        }
        self.note_state().await
    }

    /// Tells the readers to read the session again, with nothing of it changed: no activity.
    pub(super) async fn note_state(&mut self) -> Result<(), Fault> {
        self.append(Event { quiet: true, ..Self::state_event(self.state) }).await
    }

    /// A state change that tells of the host alone, such as the vault's lock: no activity.
    pub(super) async fn note_transition(&mut self, kind: FactKind, reason: Option<WaitingReason>) -> Result<(), Fault> {
        let next = self.next_state(kind, reason)?;
        self.append(Event { quiet: true, ..Self::state_event(next) }).await?;
        self.state = next;
        Ok(())
    }

    async fn persist_init(&mut self, init: Option<&Init>) -> Result<(), Fault> {
        let Some(init) = init else { return Ok(()) };
        if !fugue_platform::ids::is_uuid(&init.session_id) || init.session_id == self.info.resume_handle {
            return Ok(());
        }
        let mut event = Event::new(STATE_CHANGED);
        event.resume_handle.clone_from(&init.session_id);
        self.append(event).await?;
        self.info.resume_handle.clone_from(&init.session_id);
        Ok(())
    }

    pub(super) async fn sync_permission_mode(&mut self) -> Result<(), Fault> {
        let mode = self.live.session.permission_mode();
        if mode.is_empty() || mode == self.info.permission_mode {
            return Ok(());
        }
        let mut event = Self::state_event(self.state);
        event.permission_mode.clone_from(&mode);
        self.append(event).await?;
        self.info.permission_mode = mode;
        Ok(())
    }

    async fn sync_title(&mut self, reported: &str) -> Result<(), Fault> {
        let title = sanitize_title(reported);
        if !title.is_empty() {
            self.pending_title = title;
        }
        if self.pending_title.is_empty() || self.state.kind == SessionState::Closed {
            return Ok(());
        }
        if self.pending_title == self.title {
            self.pending_title.clear();
            return Ok(());
        }
        if !self.unlocked() {
            return Ok(());
        }
        let mut event = Self::state_event(self.state);
        event.title = Secret::new(self.pending_title.clone());
        self.append(event).await?;
        self.title = std::mem::take(&mut self.pending_title);
        Ok(())
    }

    /// The turn an item without one belongs to: Fugue's, or the only open one.
    pub(super) fn active_turn(&self) -> Option<String> {
        self.fugue_turn().or_else(|| if self.turns.len() == 1 { self.turns.first().cloned() } else { None })
    }

    async fn persist_items(&mut self, items: Vec<Item>) -> Result<(), Fault> {
        for mut item in items {
            // Not stored while the vault is locked, so no turn is opened for it either.
            if cut_off(&item) && !self.unlocked() {
                self.log_dropped(&item, "vault_locked");
                continue;
            }
            if item.turn_id.is_empty() {
                let Some(turn) = self.active_turn() else {
                    self.log_dropped(&item, "no_turn");
                    continue;
                };
                item.turn_id = turn;
            }
            let was_running = self.turns.contains(&item.turn_id);
            self.ensure_vendor_turn(&item.turn_id).await?;
            let turn = item.turn_id.clone();
            self.record(item).await?;
            if !was_running && self.turns.contains(&turn) {
                self.crash_point();
            }
        }
        Ok(())
    }

    /// Says which kind of item is not stored and why, never what it says.
    pub(super) fn log_dropped(&self, item: &Item, reason: &str) {
        self.log(LogLevel::Warn, &format!("vendor item dropped kind={} reason={reason}", item.kind.as_str()));
    }

    async fn persist_updates(&mut self, updates: Vec<Update>) -> Result<(), Fault> {
        for Update { before, after } in updates {
            self.persist_update(before, after).await?;
        }
        Ok(())
    }

    pub(super) async fn persist_update(&mut self, before: Item, mut after: Item) -> Result<(), Fault> {
        if !self.unlocked() {
            strip(&mut after);
        }
        let updated = self.host.transcripts.update_item(&self.info.id, self.sequence, &before, &after, &[]).await;
        match updated {
            Ok(()) => self.sequence += 1,
            // The vendor sent a result for output the host did not record.
            Err(err) if matches!(err.code(), Code::NotFound | Code::InvalidArgument) => {
                let line = format!("vendor item update skipped: the item was never stored kind={}", after.kind.as_str());
                self.log(LogLevel::Warn, &format!("{line} error_code={}", err.code()));
            }
            Err(err) => return Err(Fault::write("update_item", after.kind.as_str(), &err)),
        }
        Ok(())
    }

    /// Whether an item of `turn` needs the turn opened first.
    pub(super) fn opens_turn(&self, turn: &str) -> bool {
        turn.starts_with(VENDOR_TURN) && !self.turns.contains(turn) && !self.closed_turns.contains(turn)
    }

    pub(super) async fn ensure_vendor_turn(&mut self, turn: &str) -> Result<(), Fault> {
        if !self.opens_turn(turn) {
            return Ok(());
        }
        let mut event = Event::new("VendorTurnStarted");
        event.turn_id = turn.to_owned();
        "vendor".clone_into(&mut event.turn_origin);
        // Before the event: who hears of the turn may ask at once.
        self.set_open_turns(true);
        self.append(event).await?;
        self.turns.insert(turn.to_owned());
        self.log(LogLevel::Info, &format!("vendor turn started turn_id={turn}"));
        let baseline = self.baseline().await;
        // A vendor turn is transcript data: it changes no state, and the vendor may open one in
        // any state its process lives in, also while the session waits for the vault.
        self.track(turn, baseline);
        Ok(())
    }

    /// The vendor began a turn by itself: it is open at once, so that it can be stopped before it has written a row.
    async fn own_turn_began(&mut self, turn: &str) -> Result<(), Fault> {
        if !self.opens_turn(turn) && !self.turns.contains(turn) {
            return Ok(());
        }
        // Before the event: who hears of the turn may ask at once.
        self.live.gate().own = Some(turn.to_owned());
        // It is the model at work, which a locked vault does not allow: Fugue's turn would not have started either.
        // Stopped before its start snapshot, which may take long.
        let lock = self.stop_own_on_lock();
        beside(lock, Box::pin(self.ensure_vendor_turn(turn))).await?;
        self.host.activity.announce(&self.info.id);
        Ok(())
    }

    /// Ends the turns of the vendor's own that shared the turn that just ended: a send the vendor took into one of its
    /// own has that one's result. The one the vendor still runs stays.
    pub(super) async fn close_absorbed(&mut self, outcome: &str, failure: &str) -> Result<(), Fault> {
        let running = self.live.session.own_turn().map(|turn| turn.id);
        let absorbed: Vec<String> =
            self.turns.iter().filter(|id| id.starts_with(VENDOR_TURN) && running.as_ref() != Some(*id)).cloned().collect();
        for id in absorbed {
            let mut ended = Event::new(TURN_ENDED);
            ended.turn_id.clone_from(&id);
            outcome.clone_into(&mut ended.outcome);
            failure.clone_into(&mut ended.failure_code);
            self.append(ended).await?;
            self.close_turn(&id);
        }
        Ok(())
    }

    pub(super) async fn persist_turn_end(&mut self, end: TurnEnd) -> Result<(), Fault> {
        let (outcome, fact) = match end.outcome.as_str() {
            "completed" => ("completed", FactKind::TurnCompleted),
            "interrupted" => ("interrupted", FactKind::TurnInterrupted),
            _ => ("failed", FactKind::TurnFailed),
        };
        // The account classes keep their name; every other failure is the generic one.
        let failure = match (outcome, end.failure) {
            ("failed", FailureClass::Auth | FailureClass::Quota) => end.failure.as_str(),
            ("failed", _) => "vendor_failure",
            _ => "",
        };
        let ended = |turn: &str| {
            let mut event = Event::new(TURN_ENDED);
            event.turn_id = turn.to_owned();
            outcome.clone_into(&mut event.outcome);
            failure.clone_into(&mut event.failure_code);
            event
        };
        if end.turn_id.starts_with(VENDOR_TURN) {
            if !self.turns.contains(&end.turn_id) {
                return Ok(());
            }
            self.append(ended(&end.turn_id)).await?;
            self.close_turn(&end.turn_id);
            return Ok(());
        }
        // From here on a stop finds no turn: it does not wait for the work at the turn's end.
        let (turn, interrupted) = {
            let mut gate = self.live.gate();
            if gate.turn.as_deref() != Some(end.turn_id.as_str()) {
                return Ok(());
            }
            let turn = end.turn_id.clone();
            gate.turn = None;
            (turn.clone(), gate.interrupted.take() == Some(turn))
        };
        if end.undelivered {
            self.mark_undelivered(&turn).await?;
        }
        if self.vault_interrupt.as_deref() == Some(turn.as_str()) {
            return self.end_vault_locked(&turn, "interrupted", FactKind::TurnInterrupted, None).await;
        }
        if interrupted {
            return self.end_interrupted(&turn, "interrupted", FactKind::TurnInterrupted).await;
        }
        let next = self.next_state(fact, None)?;
        let mut event = ended(&turn);
        SessionState::Ready.as_str().clone_into(&mut event.state);
        self.append(event).await?;
        self.state = next;
        self.close_turn(&turn);
        self.close_absorbed(outcome, failure).await
    }

    /// Says on the row of the message sent into `turn` that the vendor never got it.
    async fn mark_undelivered(&mut self, turn: &str) -> Result<(), Fault> {
        let Some((_, id)) = self.sent_row.take().filter(|(sent_into, _)| sent_into == turn) else { return Ok(()) };
        let records = self.host.transcripts.records();
        let stored = records.stored_item(&self.info.id, &id).await.map_err(|err| Fault::write("read_message", "", &err))?;
        self.append(moved_message(stored, turn.to_owned(), MESSAGE_NOT_DELIVERED)).await
    }

    pub(super) fn close_turn(&mut self, turn: &str) {
        self.turns.remove(turn);
        self.mark_open_turns();
        if turn.starts_with(VENDOR_TURN) {
            self.closed_turns.insert(turn.to_owned());
        }
        self.log(LogLevel::Info, &format!("vendor turn ended turn_id={turn}"));
        self.host.relay.cancel_turn(&self.info.id, turn);
    }
}
