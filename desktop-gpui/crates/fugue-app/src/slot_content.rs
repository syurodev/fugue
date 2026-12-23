//! What each slot kind shows: its header (title, subtitle, a module's own buttons) and its body (the module's
//! view, the Empty slot's buttons, or the link-state screen while the host is not reachable).

use fugue_module_accounts::refresh_action;
use fugue_module_session::{centered, docked, drop_zone, header_resume, stopped_banner};
use fugue_store::{Slot, SlotId, SlotKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, IntoElement, SharedString, Window};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{labeled_icon_button, Banner, BannerTone, ButtonKind, ControlSize, EmptyState};

use crate::frame::AppFrame;
use crate::slot::{kind_icon, SlotHeader};
use ui_kit::{centered_scroll, px};

/// What stands over the composer of a new session.
pub(crate) const DRAFT_TITLE: &str = "What should the agent do?";

/// The kinds an Empty slot offers, in the order of the rail.
const OFFERS: [(SlotKind, &str); 4] =
    [(SlotKind::Session, "Session"), (SlotKind::Inbox, "Inbox"), (SlotKind::Accounts, "Accounts"), (SlotKind::Vault, "Vault")];

impl AppFrame {
    pub(crate) fn slot_header(&self, slot: Slot, cx: &App) -> SlotHeader {
        let (kind, store) = (slot.kind, self.store.read(cx));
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
            SlotKind::Subagents => {
                let Some(sid) = self.subagents_session.as_deref() else { return plain("Subagents") };
                let title = store
                    .pane(sid)
                    .map(|p| p.subagents.read(cx).state().wording().title.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "Subagents".to_owned());
                let subtitle = store.tree().session_label(sid).map(|(t, _)| t).unwrap_or_default();
                SlotHeader { subtitle: subtitle.into(), ..plain(&title) }
            }
            SlotKind::Empty => plain("Empty slot"),
            SlotKind::Session => {
                if let Some(workspace) = self.window_state.read(cx).draft().filter(|_| self.draft_slot == Some(slot.id)) {
                    let name = store.tree().workspaces().iter().find(|ws| ws.id == workspace).map(|ws| ws.name.clone()).unwrap_or_default();
                    return SlotHeader { subtitle: name.into(), ..plain("New session") };
                }
                match self.grid.session_in(slot.id).and_then(|id| store.tree().session_label(id)) {
                    Some((title, workspace)) => SlotHeader {
                        subtitle: workspace.into(),
                        extra: self.slot_views(slot.id).and_then(|views| header_resume(&views.composer, cx)),
                        ..plain(&title)
                    },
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
        let Some(active) = self.grid.slot(self.grid.active()) else { return "Fugue".into() };
        let header = self.slot_header(active, cx);
        match active.kind {
            SlotKind::Empty => "Fugue".into(),
            SlotKind::Session if !header.subtitle.is_empty() => format!("{} / {}", header.subtitle, header.title).into(),
            SlotKind::Session => "Fugue".into(),
            _ => header.title,
        }
    }

    pub(crate) fn slot_body(&mut self, slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
            SlotKind::Subagents => self.subagents_body(),
            SlotKind::Session | SlotKind::Empty => self.session_body(slot.id, window, cx),
        }
    }

    /// The slot that draws the full host-state screen: the active one, or the first that shows a module.
    fn link_state_slot(&self) -> Option<SlotId> {
        let shows = |s: &Slot| s.kind != SlotKind::Empty;
        let slots = self.grid.slots();
        slots.iter().find(|s| s.id == self.grid.active() && shows(s)).or_else(|| slots.iter().find(|s| shows(s))).map(|s| s.id)
    }

    fn session_body(&self, slot: SlotId, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A new session has no transcript: its composer stands in the middle, under the workspace's name.
        if let Some(workspace) = self.window_state.read(cx).draft().filter(|_| self.draft_slot == Some(slot)) {
            let name = self.store.read(cx).tree().workspaces().iter().find(|ws| ws.id == workspace).map(|ws| ws.name.clone());
            let body = div().flex_1().min_h_0().child(centered(DRAFT_TITLE, name.unwrap_or_default(), &self.draft_composer, cx));
            return drop_zone(&self.draft_composer, body, window, cx);
        }
        // A Session slot shows the session the grid gave it; with none there is nothing to read or write.
        let Some(views) = self.slot_views(slot) else {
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
        let (transcript, composer) = (views.transcript.clone(), views.composer.clone());
        let (team, subagents) = (views.team_card.clone(), views.subagent_card.clone());
        // The banner sits between the transcript and the composer, in the flow: the transcript gives up its height and the
        // composer does not move.
        let new_like = cx.listener({
            let composer = composer.clone();
            move |this, _, _, cx| {
                let choice = composer.read(cx).new_session_choice(cx);
                if let Some(choice) = choice {
                    this.new_session_like(choice, cx);
                }
            }
        });
        let banner = stopped_banner(&composer, new_like, cx);
        // Each pill is drawn only for a session that has what it shows, a team or runs, so the header takes no room
        // otherwise. They sit side by side and wrap in a slot too narrow for both.
        let session = self.grid.session_in(slot);
        let store = self.store.read(cx);
        let leads = session.is_some_and(|sid| store.tree().team_of(sid).is_some_and(|team| !team.children.is_empty()));
        let has_runs = session.is_some_and(|sid| store.pane(sid).is_some_and(|pane| pane.subagents.read(cx).state().list().total > 0));
        let composer_header = (leads || has_runs).then(|| {
            let pills = h_flex().flex_wrap().gap_2().children(leads.then_some(team)).children(has_runs.then_some(subagents));
            div()
                .flex_shrink_0()
                .px(px(ui_kit::GUTTER))
                .pb_1()
                .flex()
                .justify_center()
                .child(div().w_full().max_w(px(ui_kit::COMPOSER_MAX_W)).child(pills))
        });
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(self.follow_refused_banner(slot, cx))
            .child(div().flex_1().min_h_0().child(transcript))
            .children(banner)
            .children(composer_header)
            .child(docked(&composer));
        drop_zone(&composer, body, window, cx)
    }

    fn subagents_body(&self) -> AnyElement {
        let Some(sid) = self.subagents_session.as_deref() else {
            return div()
                .flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .child(EmptyState::new(kind_icon(SlotKind::Subagents), "Subagents"))
                .into_any_element();
        };
        if let Some(views) = self.session_views.get(sid) {
            return div().flex_1().min_h_0().child(views.subagents.clone()).into_any_element();
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(EmptyState::new(kind_icon(SlotKind::Subagents), "Subagents"))
            .into_any_element()
    }

    /// The store refused a set of sessions as too many: the active slot says so, in plain words, until it is dismissed.
    fn follow_refused_banner(&self, slot: SlotId, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.grid.active() != slot {
            return None;
        }
        let key = self.window_state.read(cx).key();
        let max = self.store.read(cx).follow_refused(key)?.max;
        let banner = Banner::new(BannerTone::Warning, format!("Fugue follows at most {max} sessions at once.")).action(
            format!("slot-{}-refused-dismiss", slot.get()),
            "Dismiss",
            {
                let store = self.store.downgrade();
                move |_, _, cx| {
                    store.update(cx, |store, cx| store.dismiss_follow_refused(key, cx)).ok();
                }
            },
        );
        Some(div().flex_shrink_0().px_3().pt_3().child(banner).into_any_element())
    }

    /// The Empty slot: one button per module that opens it in this slot (or focuses the slot that has it).
    fn empty_body(&self, id: SlotId, cx: &mut Context<Self>) -> AnyElement {
        let offers = OFFERS.map(|(kind, label)| {
            let icon: Lucide = kind_icon(kind);
            // A kind that is open in another slot is quieter, and says what the button does instead.
            let open = self.grid.is_open(kind) && kind != SlotKind::Session;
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
        let empty = EmptyState::new(Lucide::LayoutGrid, "Open a module").description("Choose what this slot shows.").action(choices);
        div().flex_1().min_h_0().child(centered_scroll(("empty-slot", id.get() as usize), empty)).into_any_element()
    }
}
