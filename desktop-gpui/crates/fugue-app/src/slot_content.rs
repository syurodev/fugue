//! What each slot kind shows: its header (title, subtitle, a module's own buttons) and its body (the module's
//! view, the Empty slot's buttons, or the link-state screen while the host is not reachable).

use fugue_module_accounts::refresh_action;
use fugue_module_session::{centered, docked};
use fugue_store::{Slot, SlotId, SlotKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, IntoElement, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{labeled_icon_button, ButtonKind, ControlSize, EmptyState};

use crate::frame::AppFrame;
use crate::slot::{kind_icon, SlotHeader};

/// The kinds an Empty slot offers, in the order of the rail.
const OFFERS: [(SlotKind, &str); 4] =
    [(SlotKind::Session, "Session"), (SlotKind::Inbox, "Inbox"), (SlotKind::Accounts, "Accounts"), (SlotKind::Vault, "Vault")];

impl AppFrame {
    pub(crate) fn slot_header(&self, kind: SlotKind, cx: &App) -> SlotHeader {
        let store = self.store.read(cx);
        let plain = |title: &str| SlotHeader {
            icon: kind_icon(kind),
            title: title.to_string().into(),
            subtitle: SharedString::default(),
            extra: None,
            drag: None,
        };
        match kind {
            SlotKind::Accounts => {
                SlotHeader { extra: Some(refresh_action(store.accounts(), cx).into_any_element()), ..plain("Accounts & Quota") }
            }
            SlotKind::Inbox => plain("Inbox & Approvals"),
            SlotKind::Vault => plain("Vault & Secrets"),
            SlotKind::Empty => plain("Empty slot"),
            SlotKind::Session => {
                if let Some(workspace) = store.draft() {
                    let name = store.tree().workspaces().iter().find(|ws| ws.id == workspace).map(|ws| ws.name.clone()).unwrap_or_default();
                    return SlotHeader { subtitle: name.into(), ..plain("New session") };
                }
                match store.selected().and_then(|id| store.tree().find_session(id)) {
                    Some((ws, row)) => SlotHeader { subtitle: ws.name.clone().into(), ..plain(&row.title) },
                    None => plain("Session"),
                }
            }
        }
    }

    /// The window title's breadcrumb: the active slot's workspace and title.
    pub(crate) fn breadcrumb(&self, cx: &App) -> SharedString {
        // Behind the gate the title names no module, session or workspace.
        if self.gated(cx) {
            return "Fugue".into();
        }
        let header = self.slot_header(self.grid.active_kind(), cx);
        match self.grid.active_kind() {
            SlotKind::Empty => "Fugue".into(),
            SlotKind::Session if !header.subtitle.is_empty() => format!("{} / {}", header.subtitle, header.title).into(),
            SlotKind::Session => "Fugue".into(),
            _ => header.title,
        }
    }

    pub(crate) fn slot_body(&mut self, slot: Slot, cx: &mut Context<Self>) -> AnyElement {
        if slot.kind == SlotKind::Empty {
            return self.empty_body(slot.id, cx);
        }
        if self.store.read(cx).is_live() {
            // One slot draws the whole screen; the others a line, so a lost host is not shown six times.
            let screen = if self.link_state_slot() == Some(slot.id) { self.render_link_state(cx) } else { self.render_link_state_line(cx) };
            if let Some(screen) = screen {
                return screen;
            }
        }
        match slot.kind {
            SlotKind::Accounts => div().flex_1().min_h_0().child(self.accounts.clone()).into_any_element(),
            SlotKind::Vault => div().flex_1().min_h_0().child(self.vault_slot.clone()).into_any_element(),
            SlotKind::Inbox => div().flex_1().min_h_0().child(self.inbox.clone()).into_any_element(),
            SlotKind::Session | SlotKind::Empty => self.session_body(cx),
        }
    }

    /// The slot that draws the full host-state screen: the active one, or the first that shows a module.
    fn link_state_slot(&self) -> Option<SlotId> {
        let shows = |s: &Slot| s.kind != SlotKind::Empty;
        let slots = self.grid.slots();
        slots.iter().find(|s| s.id == self.grid.active() && shows(s)).or_else(|| slots.iter().find(|s| shows(s))).map(|s| s.id)
    }

    fn session_body(&self, cx: &App) -> AnyElement {
        // A new session has no transcript: its composer stands in the middle, under the workspace's name.
        if let Some(workspace) = self.store.read(cx).draft() {
            let name = self.store.read(cx).tree().workspaces().iter().find(|ws| ws.id == workspace).map(|ws| ws.name.clone());
            return div()
                .flex_1()
                .min_h_0()
                .child(centered("New session", name.unwrap_or_default(), &self.draft_composer, cx))
                .into_any_element();
        }
        // The Session slot shows the session selected in the sidebar; with none selected there is nothing to read or write.
        let Some(views) = self.selected_session_views(cx) else {
            return div()
                .flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .child(
                    EmptyState::new(kind_icon(SlotKind::Session), "Select a session").description("Choose one in the sidebar to read it."),
                )
                .into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(div().flex_1().min_h_0().child(views.transcript.clone()))
            .child(docked(&views.composer))
            .into_any_element()
    }

    /// The Empty slot: one button per module that opens it in this slot (or focuses the slot that has it).
    fn empty_body(&self, id: SlotId, cx: &mut Context<Self>) -> AnyElement {
        let offers = OFFERS.map(|(kind, label)| {
            let icon: Lucide = kind_icon(kind);
            // A kind that is open in another slot is quieter, and says what the button does instead.
            let open = self.grid.is_open(kind);
            let look = if open { ButtonKind::Ghost } else { ButtonKind::Secondary };
            let button = labeled_icon_button(format!("slot-{}-open-{label}", id.get()), label, look, icon, ControlSize::Default, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.open_kind_in(id, kind, cx)));
            if open {
                button.tooltip("Already open: focuses it")
            } else {
                button
            }
        });
        let choices = h_flex().flex_wrap().justify_center().gap_2().children(offers);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(EmptyState::new(Lucide::LayoutGrid, "Open a module").description("Choose what this slot shows.").action(choices))
            .into_any_element()
    }
}
