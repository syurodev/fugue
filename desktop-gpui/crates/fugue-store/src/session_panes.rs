//! The panes of the sessions the app shows (FUG-435): one `SessionPane` (a transcript and a composer) per followed session,
//! kept in the order the app asked for them. A pane exists while at least one window shows its session (two windows on one
//! session share the pane); when the set changes the link is told the new set with `Command::Follow`. Updates are routed to a
//! pane by their session id, and one for a session without a pane is dropped.
//!
//! The new-session draft is not here: each window has its own draft composer (`WindowState::draft_composer`), because a draft
//! belongs to no session. The pane of the session a slot showed before the draft opened stays until it is shown again.
//!
//! In the demo (no host) each pane has its own synthetic transcript, seeded by its session id, and nothing is followed.

use fugue_hostlink::{Command, ComposerUpdate, FollowRefused, Handle, Live, RowsUpdate, SubagentsUpdate, MAX_FOLLOWED};
use gpui::prelude::*;
use gpui::{Context, Entity};

use crate::composer::ComposerStore;
use crate::composer_drafts::keep_handed;
use crate::composer_model::{is_working, Handoff, Target};
use crate::live_turn::{background_line, LiveTurn};
use crate::send_now::forget_settled;
use crate::store::SessionStore;
use crate::subagents_store::SubagentsStore;
use crate::transcript::Transcript;

/// What one followed session owns: its rows, its composer, and its subagents slot model.
#[derive(Clone)]
pub struct SessionPane {
    pub transcript: Entity<Transcript>,
    pub composer: Entity<ComposerStore>,
    pub subagents: Entity<SubagentsStore>,
}

/// Where panes come from.
enum Source {
    Host(Handle),
    /// The demo follows nothing: every session gets a synthetic pane of its own.
    Demo,
}

pub(crate) struct Panes {
    source: Source,
    /// The shown sessions, in the order the app asked for them.
    shown: Vec<(String, SessionPane)>,
    /// Composers of dropped panes that still wait for the host's answer to a write: they keep taking the answers of
    /// their session, and are let go (leaving a hand-off when the write failed) once nothing is in flight. Showing the
    /// session again takes its composer back from here.
    retiring: Vec<(String, Entity<ComposerStore>)>,
    /// What a draft or a dropped pane handed on for a session that has no pane yet.
    handoffs: Vec<(String, Handoff)>,
    /// Text typed for a session whose pane was dropped, given back when its pane is created again.
    kept: Vec<(String, String)>,
    /// Rises each time the set of panes changes, so a view of them is rebuilt only then.
    epoch: u64,
}

#[path = "session_panes_files.rs"]
mod files;

/// The most composers that wait for an answer after their pane was dropped.
const MAX_RETIRING: usize = 12;

#[path = "session_panes_lists.rs"]
mod lists;
use lists::{distinct, put, take};

impl Panes {
    pub(crate) fn live(host: Handle) -> Self {
        Self { source: Source::Host(host), shown: Vec::new(), retiring: Vec::new(), handoffs: Vec::new(), kept: Vec::new(), epoch: 0 }
    }

    pub(crate) fn demo() -> Self {
        Self { source: Source::Demo, shown: Vec::new(), retiring: Vec::new(), handoffs: Vec::new(), kept: Vec::new(), epoch: 0 }
    }

    pub(crate) fn get(&self, id: &str) -> Option<&SessionPane> {
        self.shown.iter().find(|(shown, _)| shown == id).map(|(_, pane)| pane)
    }

    pub(crate) fn ids(&self) -> Vec<String> {
        self.shown.iter().map(|(id, _)| id.clone()).collect()
    }

    /// Makes these sessions the shown ones: panes are created for the new, dropped for those no longer named, and the
    /// link is told the new set. A set over `MAX_FOLLOWED` is refused whole and nothing changes.
    pub(crate) fn show(&mut self, ids: &[String], cx: &mut Context<SessionStore>) -> Result<(), FollowRefused> {
        let wanted = distinct(ids);
        if wanted.len() > MAX_FOLLOWED {
            return Err(FollowRefused { requested: wanted.len(), max: MAX_FOLLOWED });
        }
        let held = self.ids();
        let changed = held.len() != wanted.len() || wanted.iter().any(|id| !held.contains(id));
        if changed {
            if let Source::Host(host) = &self.source {
                // First, so the topics are open when the rows reads of the new panes are answered.
                host.send(Command::Follow(wanted.clone()));
            }
        }
        let mut old = std::mem::take(&mut self.shown);
        for id in wanted {
            match old.iter().position(|(shown, _)| *shown == id) {
                Some(at) => self.shown.push(old.swap_remove(at)),
                None => {
                    let pane = self.create(&id, cx);
                    self.shown.push((id, pane));
                }
            }
        }
        for (id, pane) in old {
            pane.transcript.update(cx, |t, cx| t.release_pane(cx));
            self.release(id, pane.composer, cx);
        }
        self.drop_adopted_sends();
        if changed {
            self.epoch += 1;
        }
        Ok(())
    }

    /// A pane no longer shown: its composer waits on while a write is in flight, else it leaves what it holds.
    fn release(&mut self, id: String, composer: Entity<ComposerStore>, cx: &mut Context<SessionStore>) {
        // The demo's composers have nothing to wait for; only their files move on.
        if matches!(self.source, Source::Demo) && composer.read(cx).state().files.is_empty() {
            return;
        }
        composer.update(cx, |c, _| c.unhold());
        if composer.read(cx).writing() {
            self.retiring.push((id, composer));
            if self.retiring.len() > MAX_RETIRING {
                // The host never answered it: let go of the oldest. Its text is already in `kept`.
                let (old_id, old) = self.retiring.remove(0);
                if let Some(handoff) = old.update(cx, |c, _| c.leave(&old_id, String::new())) {
                    self.put_handoff(&old_id, handoff);
                }
            }
        } else if let Some(handoff) = composer.update(cx, |c, _| c.leave(&id, String::new())) {
            self.put_handoff(&id, handoff);
        }
    }

    fn create(&mut self, id: &str, cx: &mut Context<SessionStore>) -> SessionPane {
        let target = Target::Session(id.to_owned());
        let revived = self.retiring.iter().position(|(key, _)| key == id).map(|at| self.retiring.remove(at).1);
        let pane = match &self.source {
            Source::Demo => SessionPane {
                transcript: cx.new(|cx| Transcript::demo_for(id, cx)),
                composer: cx.new(|_| ComposerStore::new(None)),
                subagents: cx.new(|cx| SubagentsStore::demo(id.to_owned(), cx)),
            },
            Source::Host(host) => {
                let (transcript_host, composer_host) = (host.clone(), host.clone());
                let transcript = cx.new(|cx| Transcript::live(transcript_host, cx));
                transcript.update(cx, |t, cx| t.select(Some(id.to_owned()), cx));
                let composer = match revived {
                    Some(composer) => {
                        composer.update(cx, |c, cx| c.detach(cx));
                        composer
                    }
                    None => cx.new(|_| ComposerStore::new(Some(composer_host))),
                };
                let subagents = cx.new(|cx| SubagentsStore::live(host.clone(), id.to_owned(), cx));
                SessionPane { transcript, composer, subagents }
            }
        };
        let handoff = take(&mut self.handoffs, id);
        let kept = take(&mut self.kept, id);
        pane.composer.update(cx, |composer, cx| {
            if let Some(handoff) = handoff {
                composer.adopt(handoff, cx);
            }
            composer.keep_text(id, kept.unwrap_or_default());
            composer.want(target, cx);
        });
        pane
    }

    #[cfg(test)]
    pub(crate) fn retiring_len(&self) -> usize {
        self.retiring.len()
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Text typed in the composer of a session whose pane is gone. Text the host already took (a send in flight
    /// answered with success) is not given back.
    pub(crate) fn keep_text(&mut self, id: &str, text: String) {
        if text.is_empty() {
            take(&mut self.kept, id);
        } else {
            put(&mut self.kept, id, text);
        }
    }

    /// A draft's first send failed after its session started: the session's composer takes over, now or when its pane exists.
    pub(crate) fn hand_off(&mut self, handoff: Handoff, cx: &mut Context<SessionStore>) {
        match self.get(&handoff.session_id) {
            Some(pane) => pane.composer.update(cx, |composer, cx| composer.adopt(handoff, cx)),
            None => {
                keep_handed(&handoff.session_id, &handoff.text, cx);
                self.put_handoff(&handoff.session_id.clone(), handoff);
            }
        }
    }

    pub(crate) fn rows(&self, update: RowsUpdate, cx: &mut Context<SessionStore>) {
        let (RowsUpdate::Window { session_id, .. }
        | RowsUpdate::Item { session_id, .. }
        | RowsUpdate::Detail { session_id, .. }
        | RowsUpdate::LocalImage { session_id, .. }
        | RowsUpdate::RemoteImage { session_id, .. }
        | RowsUpdate::Attachment { session_id, .. }) = &update;
        if let Some(pane) = self.get(session_id) {
            // A subagent's rows ask for their own details; those answers are not the transcript's.
            let Some(update) = pane.subagents.update(cx, |s, cx| s.claim_rows(update, cx)) else { return };
            if pane.transcript.update(cx, |t, cx| t.apply_rows(update, cx)) {
                pane.composer.update(cx, |c, cx| c.refresh_context_usage(cx));
            }
            forget_settled(pane, cx);
        }
    }

    pub(crate) fn subagents(&self, update: SubagentsUpdate, cx: &mut Context<SessionStore>) {
        let (SubagentsUpdate::List { session_id, .. } | SubagentsUpdate::Rows { session_id, .. }) = &update;
        if let Some(pane) = self.get(session_id) {
            pane.subagents.update(cx, |s, cx| s.apply(update, cx));
        }
    }

    pub(crate) fn live_change(&self, session_id: &str, change: Live, cx: &mut Context<SessionStore>) {
        if let Some(pane) = self.get(session_id) {
            let refresh_subagents = !matches!(change, Live::Deltas { .. });
            pane.transcript.update(cx, |t, cx| t.apply_live(session_id, change, cx));
            if refresh_subagents {
                pane.subagents.update(cx, |s, cx| s.on_transcript_event(cx));
            }
            forget_settled(pane, cx);
        }
    }

    /// An answer for a session's composer. `None` back means it is not a session's (a draft's): the caller keeps it.
    pub(crate) fn composer(&mut self, update: ComposerUpdate, cx: &mut Context<SessionStore>) -> Option<ComposerUpdate> {
        let owner = match &update {
            ComposerUpdate::State { session_id, .. }
            | ComposerUpdate::Written { session_id, .. }
            | ComposerUpdate::Line { session_id, .. }
            | ComposerUpdate::Note { session_id, .. }
            | ComposerUpdate::Hurried { session_id, .. } => session_id.clone(),
            ComposerUpdate::Draft { session_id: Some(session_id), .. }
            | ComposerUpdate::Menu { session_id: Some(session_id), .. }
            | ComposerUpdate::Checked { session_id: Some(session_id), .. } => session_id.clone(),
            ComposerUpdate::Draft { session_id: None, .. }
            | ComposerUpdate::Checked { session_id: None, .. }
            | ComposerUpdate::Menu { session_id: None, .. }
            | ComposerUpdate::Started { .. } => return Some(update),
        };
        if let Some(pane) = self.get(&owner) {
            let is_state = matches!(update, ComposerUpdate::State { .. });
            let written_op = match &update {
                ComposerUpdate::Written { op, .. } => Some(*op),
                _ => None,
            };
            if let Some(op) = written_op {
                pane.transcript.update(cx, |t, cx| t.on_task_control_written(op, cx));
                pane.subagents.update(cx, |s, cx| s.on_task_control_written(op, cx));
                if matches!(op, fugue_hostlink::Write::BackgroundTask | fugue_hostlink::Write::StopTask) {
                    return None;
                }
            }
            if let ComposerUpdate::Hurried { item_id, command_id, .. } = &update {
                pane.transcript.update(cx, |t, cx| t.on_sent_now(item_id, command_id, cx));
            }
            pane.composer.update(cx, |c, cx| c.apply(update, cx));
            forget_settled(pane, cx);
            if is_state {
                // The host's words about the running turn travel with the session's facts (FUG-559).
                let info = pane.composer.read(cx).state().info().cloned();
                let turn = info.as_ref().and_then(LiveTurn::of);
                if info.as_ref().is_some_and(|info| !is_working(&info.state)) {
                    pane.composer.update(cx, |c, cx| c.forget_send_now_failure(cx));
                }
                let background = info.as_ref().and_then(background_line);
                pane.transcript.update(cx, |t, cx| {
                    if let Some(info) = info {
                        pane.subagents.update(cx, |s, _| s.set_image_scope(info.workspace_id.clone(), info.root_name.clone()));
                        t.set_image_scope(info.workspace_id, info.root_name);
                        let tc = crate::task_controls::TaskControls {
                            enabled: info.background_task_control,
                            background_label: info.task_background_label,
                            stop_label: info.task_stop_label,
                        };
                        pane.subagents.update(cx, |s, cx| s.set_task_controls(tc.clone(), cx));
                        t.set_task_controls(tc, cx);
                        let words = crate::send_now::SendNowWords { label: info.send_now_label, tooltip: info.send_now_tooltip };
                        t.set_send_now(words, cx);
                    }
                    t.set_live_turn(turn, cx);
                    t.set_background_line(background, cx);
                });
            }
        } else if let Some(at) = self.retiring.iter().position(|(id, _)| *id == owner) {
            let composer = self.retiring[at].1.clone();
            if let ComposerUpdate::Written { result: Ok(()), .. } = &update {
                // The host took the prompt: its text is not given back when the session is shown again.
                let sent = composer.read(cx).state().sent_text(&owner).map(str::to_owned);
                if sent.is_some_and(|sent| self.kept.iter().any(|(id, text)| *id == owner && text.trim_end() == sent)) {
                    take(&mut self.kept, &owner);
                }
            }
            composer.update(cx, |c, cx| c.apply(update, cx));
            self.sweep(cx);
        }
        None
    }

    /// Lets go of the retiring composers with nothing in flight, keeping a failed write's error and retry.
    fn sweep(&mut self, cx: &mut Context<SessionStore>) {
        let (waiting, done): (Vec<_>, Vec<_>) = std::mem::take(&mut self.retiring).into_iter().partition(|(_, c)| c.read(cx).writing());
        self.retiring = waiting;
        for (id, composer) in done {
            // The typed text moves into a hand-off only when there is a failure to show with it; else it stays kept.
            let text = self.kept.iter().find(|(key, _)| *key == id).map(|(_, text)| text.clone()).unwrap_or_default();
            if let Some(handoff) = composer.update(cx, |c, _| c.leave(&id, text)) {
                take(&mut self.kept, &id);
                self.put_handoff(&id, handoff);
            }
        }
    }

    /// The link came back: every pane's composer forgets what was in flight.
    pub(crate) fn reconnected(&mut self, cx: &mut Context<SessionStore>) {
        self.drop_adopted_sends();
        for (_, pane) in self.distinct_panes() {
            pane.composer.update(cx, |c, cx| c.reconnected(cx));
            pane.transcript.update(cx, |t, cx| {
                t.reconnected_rows(cx);
                t.reconnected_pictures(cx);
            });
        }
        for (_, composer) in &self.retiring {
            composer.update(cx, |c, cx| c.reconnected(cx));
        }
        self.sweep(cx);
    }

    /// The `vendor-sessions` or `interaction` topic said a session's state may have moved.
    pub(crate) fn signal(&self, cx: &mut Context<SessionStore>) {
        for (_, pane) in self.distinct_panes() {
            pane.composer.update(cx, |c, cx| c.signal(cx));
        }
    }

    /// The vault locked or unlocked: wipe cached images and subagents on lock, read what was held back on unlock.
    pub(crate) fn set_vault_locked(&self, locked: bool, cx: &mut Context<SessionStore>) {
        for (_, pane) in self.distinct_panes() {
            pane.transcript.update(cx, |t, cx| t.set_vault_locked(locked, cx));
            pane.subagents.update(cx, |s, cx| s.set_vault_locked(locked, cx));
            pane.composer.update(cx, |c, cx| c.set_vault_locked(locked, cx));
        }
        // A composer let go mid-write still holds what was read and any sign-in.
        for (_, composer) in &self.retiring {
            composer.update(cx, |c, cx| c.set_vault_locked(locked, cx));
        }
    }

    /// The panes once each.
    fn distinct_panes(&self) -> impl Iterator<Item = &(String, SessionPane)> {
        let mut seen: Vec<gpui::EntityId> = Vec::new();
        self.shown.iter().filter(move |(_, pane)| {
            let id = pane.composer.entity_id();
            let fresh = !seen.contains(&id);
            seen.push(id);
            fresh
        })
    }
}

impl SessionStore {
    /// The pane of a shown session: its transcript and its composer. One per session, whichever windows show it.
    pub fn pane(&self, session_id: &str) -> Option<&SessionPane> {
        self.panes.get(session_id)
    }
    /// The sessions that have a pane, in the order they were asked for.
    pub fn pane_ids(&self) -> Vec<String> {
        self.panes.ids()
    }
    /// The sessions a saved layout restored: the host is expected to list them, so one it never lists is reaped (`reap_gone_sessions`).
    pub fn expect_sessions_listed(&mut self, ids: &[String]) {
        self.tree.expect_listed(ids);
    }
    /// Text typed in the composer of a session whose pane was just dropped: it comes back with the next pane.
    pub fn keep_session_text(&mut self, session_id: &str, text: String) {
        self.panes.keep_text(session_id, text);
    }
    /// Rises each time the set of panes changes.
    pub fn pane_epoch(&self) -> u64 {
        self.panes.epoch()
    }
}
