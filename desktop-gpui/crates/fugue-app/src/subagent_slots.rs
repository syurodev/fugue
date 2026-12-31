//! The Subagents slots (FUG-712): which run of which session each shows, and the one way in. A run is shown by one slot
//! of a window at most: whatever asks for one that is on screen focuses it. Nothing here is saved with the layout.

use std::sync::Arc;

use fugue_module_session::{OpenFile, SubagentsSlotView};
use fugue_store::{SlotId, SlotKind, SubagentsStore};
use gpui::prelude::*;
use gpui::{App, Context, Entity};
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;

use crate::frame::AppFrame;

const NO_ROOM: &str = "No slot is free to show the subagent: close one first";

/// What one Subagents slot holds. The store follows its run for as long as this is held.
pub(crate) struct RunSlot {
    pub(crate) session: String,
    pub(crate) store: Entity<SubagentsStore>,
    pub(crate) view: Entity<SubagentsSlotView>,
}

/// Where a run was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    /// A plain press outside the Subagents slots: the card, a report row.
    Plain,
    /// A plain press in this slot's own list.
    In(SlotId),
    /// A slot of its own.
    Apart,
}

impl AppFrame {
    /// Shows `run` of `session`, or the session's list without one.
    pub(crate) fn show_run(&mut self, session: &str, run: Option<&str>, ask: Ask, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        let slot = match self.showing(session, run, cx) {
            // A run never opens twice. A list is only gone to, not doubled, by a plain press.
            Some(shown) if run.is_some() || ask != Ask::Apart => {
                // A run that did not load is asked for again; one that did keeps its rows.
                if run.is_some() {
                    self.fill_run_slot(shown, session, run, cx);
                }
                shown
            }
            _ => {
                let Some(slot) = self.run_target(session, ask) else {
                    return warn(NO_ROOM, cx);
                };
                if !self.fill_run_slot(slot, session, run, cx) {
                    return;
                }
                slot
            }
        };
        self.grid.focus(slot);
        self.focus_request = true;
        self.grid_changed(cx);
    }

    /// The slot that shows `run` of `session` now, the last active one first. Two sessions may each have a run of one id.
    fn showing(&self, session: &str, run: Option<&str>, cx: &App) -> Option<SlotId> {
        let shows: Vec<SlotId> = self
            .run_slots
            .iter()
            .filter(|(_, held)| held.session == session && held.store.read(cx).state().selected_id() == run)
            .map(|(slot, _)| *slot)
            .collect();
        self.grid.last_active(&shows)
    }

    /// The slot a run not on screen goes to: for a plain press the slot pressed in, else the last active Subagents slot,
    /// of the same session first; else a new one, which replaces no session, draft, run or the active slot.
    fn run_target(&mut self, session: &str, ask: Ask) -> Option<SlotId> {
        let held: Vec<SlotId> = self.grid.slots().iter().filter(|slot| slot.kind == SlotKind::Subagents).map(|slot| slot.id).collect();
        let same: Vec<SlotId> =
            held.iter().copied().filter(|slot| self.run_slots.get(slot).is_some_and(|held| held.session == session)).collect();
        match ask {
            Ask::In(slot) => return Some(slot),
            Ask::Plain => {
                if let Some(slot) = self.grid.last_active(&same).or_else(|| self.grid.last_active(&held)) {
                    return Some(slot);
                }
            }
            Ask::Apart => {}
        }
        let kept: Vec<SlotId> = self
            .grid
            .slots()
            .iter()
            .filter(|slot| matches!(slot.kind, SlotKind::Session | SlotKind::Subagents) || self.draft_slot == Some(slot.id))
            .map(|slot| slot.id)
            .collect();
        self.grid.open_run_slot(|slot| kept.contains(&slot))
    }

    /// Points `slot` at the run, with the store and view it has for that session or new ones.
    fn fill_run_slot(&mut self, slot: SlotId, session: &str, run: Option<&str>, cx: &mut Context<Self>) -> bool {
        if self.run_slots.get(&slot).is_none_or(|held| held.session != session) {
            let Some(held) = self.new_run_slot(slot, session, cx) else { return false };
            self.run_slots.insert(slot, held);
        }
        let Some(held) = self.run_slots.get(&slot) else { return false };
        held.store.update(cx, |store, cx| match run {
            Some(run) => store.open_run(run.to_owned(), cx),
            None => store.back_to_list(cx),
        });
        true
    }

    fn new_run_slot(&self, slot: SlotId, session: &str, cx: &mut Context<Self>) -> Option<RunSlot> {
        let store = self.store.read(cx);
        let pane = store.pane(session)?.clone();
        let approvals = store.approvals().clone();
        let follower = pane.subagents.update(cx, |list, cx| list.follow(cx));
        let (inbox, files, picks) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        let (of_files, of_picks) = (session.to_owned(), session.to_owned());
        let open_file: OpenFile = Arc::new(move |file, cx| {
            files.update(cx, |this, cx| this.open_file(&of_files, &file, cx)).ok();
        });
        let view = cx.new(|cx| {
            SubagentsSlotView::new(
                follower.clone(),
                pane.transcript.clone(),
                approvals,
                move |request_id, cx| {
                    inbox.update(cx, |this, cx| this.open_inbox(Some(request_id), cx)).ok();
                },
                open_file,
                move |run, apart, cx| {
                    let ask = if apart { Ask::Apart } else { Ask::In(slot) };
                    picks.update(cx, |this, cx| this.show_run(&of_picks, Some(&run), ask, cx)).ok();
                },
                cx,
            )
        });
        Some(RunSlot { session: session.to_owned(), store: follower, view })
    }

    /// Lets go of what a slot that is closed, or shows something else now, held: its run is followed no more.
    pub(crate) fn prune_run_slots(&mut self) {
        let grid = &self.grid;
        self.run_slots.retain(|slot, _| grid.slot(*slot).is_some_and(|slot| slot.kind == SlotKind::Subagents));
    }

    /// The sessions of the runs on screen: followed while there is room, and never a reason to refuse a session.
    pub(crate) fn run_sessions(&self) -> Vec<String> {
        let shows = |slot: &SlotId| self.grid.slot(*slot).is_some_and(|slot| slot.kind == SlotKind::Subagents);
        let mut sessions: Vec<String> =
            self.run_slots.iter().filter(|(slot, _)| shows(slot)).map(|(_, held)| held.session.clone()).collect();
        sessions.sort();
        sessions.dedup();
        sessions
    }

    /// Closes the slots of runs whose session is one of `gone`.
    fn close_runs(&mut self, gone: impl Fn(&str) -> bool) -> bool {
        let slots: Vec<SlotId> = self.run_slots.iter().filter(|(_, held)| gone(&held.session)).map(|(slot, _)| *slot).collect();
        for slot in &slots {
            self.run_slots.remove(slot);
            self.grid.close(*slot);
            self.slot_focus.remove(slot);
        }
        !slots.is_empty()
    }

    /// The host lists these sessions no longer: their slots close.
    pub(crate) fn forget_runs(&mut self, sessions: &[String]) -> bool {
        self.close_runs(|session| sessions.iter().any(|gone| gone == session))
    }

    /// A session held only by a run gave its place to one a window shows, here or in another window.
    pub(crate) fn give_way(&mut self, cx: &mut Context<Self>) -> bool {
        let store = self.store.read(cx);
        let gone: Vec<String> = self.run_sessions().into_iter().filter(|session| store.pane(session).is_none()).collect();
        let closed = self.close_runs(|session| gone.iter().any(|left| left == session));
        if closed {
            warn(GAVE_WAY, cx);
            self.touch_layout(cx);
            cx.notify();
        }
        closed
    }

    /// The title of a Subagents slot, naming its subagent, and the session under it.
    pub(crate) fn run_names(&self, slot: SlotId, cx: &App) -> (String, String) {
        let Some(held) = self.run_slots.get(&slot) else { return ("Subagents".to_owned(), String::new()) };
        let state = held.store.read(cx).state();
        let title = state.selected_run().map(|run| run.title.clone()).filter(|title| !title.is_empty());
        let title = title.or_else(|| Some(state.wording().title.clone()).filter(|title| !title.is_empty()));
        let session = self.store.read(cx).tree().session_label(&held.session).map(|(title, _)| title).unwrap_or_default();
        (title.unwrap_or_else(|| "Subagents".to_owned()), session)
    }
}

const GAVE_WAY: &str = "A subagent slot closed to make room for a session.";

/// Says it in the frame's own window, in front or not.
fn warn(words: &'static str, cx: &mut Context<AppFrame>) {
    let frame = cx.entity_id();
    cx.defer(move |cx| {
        let _ = cx.with_window(frame, |window, cx| window.push_notification(Notification::warning(words), cx));
    });
}

#[cfg(test)]
#[path = "subagent_slots_tests.rs"]
mod tests;
