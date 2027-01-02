//! Which slot a request of an agent gets (FUG-514; the rest is in `agent_screens.rs`): the one that is there, one made
//! for it without taking anything from the user, or none, which the user is told.

use fugue_store::{Opened, SlotId, SlotKind, Split};
use gpui::{Context, SharedString, Window};

use crate::frame::AppFrame;
use crate::slot_content::module_label;

/// A slot is there or could be made, and a maximized one stands in the way.
pub(crate) const RESTORE_SLOT: &str = "An agent wants to show something. Restore the slot to see it.";
/// The grid has no room for another slot.
pub(crate) const CLOSE_SLOT: &str = "An agent wants to show something. Close a slot to see it.";

/// Only the user may open the slot yet, named `label` as the app names its module.
pub(crate) fn open_words(label: &str) -> SharedString {
    format!("An agent wants to show something. Open {label} to see it.").into()
}
/// How often at most the user is told.
const ROOM_EVERY_MS: i64 = 60_000;

/// One notice while anything waits without room, whatever and however much it is.
#[derive(Default)]
pub(crate) struct RoomNotice {
    /// Said for what waits now.
    told: bool,
    said_at: Option<i64>,
}

/// Where a slot can be made.
enum Place {
    Empty(SlotId),
    Split(SlotId, Split),
}

impl AppFrame {
    /// True while a slot of `kind` is drawn: there is one, and none stands maximized over it.
    pub(crate) fn on_screen(&self, kind: SlotKind) -> bool {
        self.grid.is_open(kind) && (self.grid.maximized().is_none() || self.grid.active_kind() == kind)
    }

    /// The module's step on opening, for the request's workspace, as a press from a session there would take it.
    /// `None` leaves the workspace to the module.
    pub(crate) fn move_for_agent(&mut self, kind: SlotKind, workspace_id: Option<&str>, read: bool, cx: &mut Context<Self>) {
        let listed = |id: &&str| self.store.read(cx).tree().workspaces().iter().any(|ws| ws.id == *id);
        let workspace = workspace_id.filter(listed).map(str::to_owned);
        self.slot_opened(kind, workspace, None, read, cx);
        self.save_layout(cx);
        cx.notify();
    }

    /// The user pressed for it: the slot opens and takes the keyboard as for any press, replacing the active one when
    /// the grid is full.
    pub(crate) fn press_for_agent(&mut self, kind: SlotKind, aim: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.travel_press(window, cx, |this, cx| {
            if this.grid.open_beside_active(kind) != Opened::Refused {
                this.aim_for_agent(kind, aim, cx);
                this.focus_request = true;
                this.grid_changed(cx);
            }
        });
    }

    /// An Empty slot, else the room beside the active one, else under one that has room.
    fn place_for_agent(&self, window: &Window, cx: &Context<Self>) -> Option<Place> {
        let active = self.grid.active();
        let slots = self.grid.slots();
        // Not the Empty slot that holds the keyboard: its buttons would go from under it.
        let free = slots.iter().find(|slot| slot.kind == SlotKind::Empty && !self.slot_holds_focus(slot.id, window, cx));
        if let Some(slot) = free {
            return Some(Place::Empty(slot.id));
        }
        let besides = [(active, Split::Right), (active, Split::Down)];
        let mut rooms = besides.into_iter().chain(slots.iter().map(|slot| (slot.id, Split::Down)));
        rooms.find(|(id, split)| self.grid.can_split(*id, *split)).map(|(id, split)| Place::Split(id, split))
    }

    /// Opens the slot of `kind` when it is not there. The active slot stays the active one and keeps the keyboard.
    /// Nothing is replaced or closed, and a maximized slot stays as it is.
    pub(crate) fn open_for_agent(&mut self, kind: SlotKind, aim: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        // A kind the grid refuses would leave the slot made for it empty.
        if kind == SlotKind::Empty || kind.needs_payload() || self.grid.is_open(kind) || self.grid.maximized().is_some() {
            return;
        }
        let Some(place) = self.place_for_agent(window, cx) else { return };
        let active = self.grid.active();
        // The grid moves as for a press, so that it is seen where the slot came from.
        self.travel(true, active, window, cx, |this, cx| {
            let target = match place {
                Place::Empty(id) => Some(id),
                Place::Split(id, split) => this.grid.split(id, split),
            };
            if let Some(target) = target {
                this.grid.open_kind(target, kind);
                this.grid.focus(active);
                this.aim_for_agent(kind, aim, cx);
                this.grid_changed(cx);
            }
        });
    }

    /// The name of a workspace from the window's own tree, as one line of at most `max` characters; `None` when it is
    /// not listed.
    pub(crate) fn workspace_name(&self, id: &str, max: usize, cx: &Context<Self>) -> Option<String> {
        let listed = self.store.read(cx).tree().workspaces().iter().find(|ws| ws.id == id)?;
        let (name, cut) = ui_kit::one_line(&listed.name, max);
        Some(format!("{name}{}", if cut { "\u{2026}" } else { "" }))
    }

    /// What the user can do for a request of `kind` that has no slot on screen. Restoring is enough when its slot is
    /// there or one could be made. With room, and a stored layout still to be restored, no request may open the slot:
    /// the user's own press does. Else only closing one helps.
    pub(crate) fn room_words(&self, kind: SlotKind, window: &Window, cx: &Context<Self>) -> SharedString {
        let (open, room) = (self.grid.is_open(kind), self.place_for_agent(window, cx).is_some());
        if self.grid.maximized().is_some() && (open || room) {
            return RESTORE_SLOT.into();
        }
        let unsettled = !self.layout.read(cx).restore_settled();
        match module_label(kind).filter(|_| unsettled && room && !open) {
            Some(label) => open_words(label),
            None => CLOSE_SLOT.into(),
        }
    }

    /// `words` while something waits without room. Said once, and again only after nothing has waited.
    pub(crate) fn say_room(&mut self, words: Option<SharedString>, cx: &mut Context<Self>) {
        let Some(words) = words else {
            self.agent.room.told = false;
            return;
        };
        let now = self.window_state.read(cx).agent().read(cx).now_ms(cx);
        let lately = self.agent.room.said_at.is_some_and(|at| now - at < ROOM_EVERY_MS);
        if self.agent.room.told || lately {
            return;
        }
        self.agent.room = RoomNotice { told: true, said_at: Some(now) };
        self.warn(words, cx);
    }
}
