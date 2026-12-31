//! The subagent card (FUG-590): a press on the pill in the composer's row grows it into a floating card that lists
//! the session's runs, and only a press on a run, or on the card's title, opens the Subagents slot. The card itself
//! is `card_shell`; `subagent_card_parts` says what is on it.

use std::rc::Rc;

use fugue_store::{SessionStore, SubagentsStore};
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, FocusHandle, IntoElement, Render, Window};

use ui_kit::{Tokens, RADIUS_CONTROL};

use crate::card_parts::layout_above;
use crate::card_shell::{pill_focus, CardHost, CardShell, Paint, Pill, Room};
use crate::subagent_card_parts::Card;
use crate::subagents_header::{pill_content, Activity, Ring};

/// Opens a Subagents slot: on this run, or on the list without one; `true` asks for a slot of its own (FUG-712).
type OpenRun = Rc<dyn Fn(Option<String>, bool, &mut App)>;

/// The pill and its card, for one session in one window.
pub struct SubagentCard {
    pub(crate) store: Entity<SubagentsStore>,
    sessions: Entity<SessionStore>,
    session_id: String,
    on_open_slot: OpenRun,
    pub(crate) shell: CardShell,
    was_locked: bool,
    /// The rows of the card as last drawn, so that a press knows which run it is on.
    run_ids: Vec<String>,
    /// Takes the keyboard when the pill goes from under its card: the composer's field.
    fallback: FocusHandle,
    /// What the composer's row has room for.
    pub(crate) room: Room,
}

impl CardHost for SubagentCard {
    fn shell(&self) -> &CardShell {
        &self.shell
    }

    fn shell_mut(&mut self) -> &mut CardShell {
        &mut self.shell
    }
}

impl SubagentCard {
    pub fn new(
        store: Entity<SubagentsStore>,
        sessions: Entity<SessionStore>,
        session_id: String,
        on_open_slot: impl Fn(Option<String>, bool, &mut App) + 'static,
        fallback: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&store, window, |this, store, window, cx| {
            // A vault that locks, or a list that empties, takes the card down at once, so it does not come back by itself.
            let state = store.read(cx).state();
            let (locked, empty) = (state.locked(), state.list().total <= 0);
            if empty {
                // The pill goes with the last run.
                this.shell.lose_anchor(Some(&this.fallback), window, cx);
            } else if locked && !this.was_locked {
                let sessions = this.sessions.read(cx);
                if sessions.is_live() && sessions.vault_blocks(cx) {
                    this.shell.lose_anchor(None, window, cx);
                } else {
                    this.shell.back_to_anchor(window, cx);
                }
            }
            this.was_locked = locked;
            cx.notify();
        })
        .detach();
        let focus = pill_focus(cx);
        Self {
            was_locked: store.read(cx).state().locked(),
            store,
            sessions,
            session_id,
            on_open_slot: Rc::new(on_open_slot),
            shell: CardShell::new(focus, window, cx),
            run_ids: Vec::new(),
            fallback,
            room: Room::default(),
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shell.toggle(window, cx);
    }

    /// How many runs the session has, which is 0 when there is no pill.
    pub(crate) fn agents(&self, cx: &App) -> usize {
        usize::try_from(self.store.read(cx).state().list().total).unwrap_or(0)
    }

    /// The card's title: the slot, on its list. A card on its way out takes no press.
    pub(crate) fn open_list(&mut self, cx: &mut Context<Self>) {
        if !self.shell.open {
            return;
        }
        self.shell.close(None, cx);
        (self.on_open_slot)(None, false, cx);
    }

    /// A row: the slot, drilled into that run; the last line of a long list opens the list.
    pub(crate) fn open_row(&mut self, ix: usize, apart: bool, cx: &mut Context<Self>) {
        let Some(run_id) = self.run_ids.get(ix).cloned() else {
            self.open_list(cx);
            return;
        };
        if !self.shell.open {
            return;
        }
        self.shell.close(None, cx);
        (self.on_open_slot)(Some(run_id), apart, cx);
    }
}

impl Render for SubagentCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let u = self.shell.progress(window, cx);
        // The rows are built only while the card is out.
        let Some(mut card) = Card::read(&self.store, &self.sessions, &self.session_id, u > 0.0, cx) else {
            self.shell.open = false;
            return div();
        };
        self.run_ids = (0..card.row_count()).map_while(|ix| card.run_id(ix)).collect();
        self.shell.sync((u > 0.0).then(|| card.row_count()), window, cx);
        // The pill and the card share one list, so that each avatar flies from where it stands.
        card.faces.truncate(1 + self.room.runs);
        let more = self.agents(cx).saturating_sub(card.faces.len() - 1);
        let anchor = self.shell.anchor.get();
        let layout = layout_above(card.row_count(), card.has_footer(), anchor, window.viewport_size());
        let pill = self.shell.pill(
            Pill {
                id: "composer-subagents-button",
                label: card.label.clone(),
                tooltip: card.tooltip.clone(),
                faces: &card.faces,
                more,
                busy: card.working > 0,
                mark: self.room.mark,
                shown: u <= 0.0 || !layout.covers(anchor),
                toggle: Self::toggle,
            },
            cx,
        );
        let overlay = (u > 0.0).then(|| {
            let content = self.body(&card, u, layout, cx);
            let activity = Activity::at_rest(card.working > 0 && self.room.mark);
            let ring = Ring::flat(Tokens::of(cx).panel_fill);
            let left = pill_content(&card.faces, more, false, activity, &ring, cx).into_any_element();
            let paint = Paint { u, layout, radius: RADIUS_CONTROL, left_behind: Some(left), faces: &card.faces, content };
            self.shell.overlay(paint, window, cx)
        });
        div().flex().child(pill).children(overlay)
    }
}
