//! The app frame: the view that lays out the title bar, the rail, the sidebar island and the slot islands,
//! and reads everything it shows from the session store.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use std::collections::HashMap;

use fugue_module_accounts::AccountsView;
use fugue_module_code::{CodeAction, CodeSlot};
use fugue_module_session::{Arrival, Composer, InboxSlotView, SessionTreeView};
use fugue_module_vault::{VaultGateView, VaultSlotView};
use fugue_store::{
    is_main_window, DropZone, GridModel, LayoutStore, NewSessionAsked, Opened, SessionRowOpened, SessionStartedByDraft, SessionStore,
    SessionsGone, SlotId, SlotKind, WindowState,
};
use gpui::prelude::*;
use gpui::{div, App, Context, Div, Entity, FocusHandle, IntoElement, Render, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use ui_kit::{Reveal, Tokens};

use crate::grid_keys::{
    CancelSlotDrag, FocusSlot1, FocusSlot2, FocusSlot3, FocusSlot4, FocusSlot5, FocusSlot6, ToggleAgentPanel, ToggleMaximize, KEY_CONTEXT,
};
use crate::grid_motion::SlotMotion;
use crate::grid_view::{GridBounds, GAP};
use crate::host_start::HostStart;
use crate::module_switch::Switch;
use crate::modules::{has_view, Section};
use crate::perf::{self, Perf};
use crate::session_views::SessionViews;
use ui_kit::px;

/// Where `open_with` puts a module.
enum Place {
    In(SlotId),
    /// Next to the active slot (`GridModel::open_beside_active`).
    Beside,
}

/// A slot's focus handle and the subscription that makes the slot active when focus comes into it.
pub(crate) struct SlotFocus {
    pub(crate) handle: FocusHandle,
    pub(crate) _subscription: Subscription,
}

/// What a main window's frame is built from: the app's one store and host starter, and the pool id this window holds.
pub struct FrameInit {
    pub launched: Instant,
    pub store: Entity<SessionStore>,
    pub starter: Option<Entity<HostStart>>,
    pub window_id: &'static str,
    /// True in the demo (`FUGUE_DEMO=1`): there is no host and the ES-E01 full-load state may apply.
    pub demo: bool,
}

/// The frame's view state: what the sidebar filter and layout need, nothing more. The sessions, the connection and the
/// other app-wide state live in the store, which every window shares; what is the window's own (its layout, draft and
/// highlighted row) is in its `WindowState`.
pub struct AppFrame {
    pub filter: Entity<InputState>,
    pub store: Entity<SessionStore>,
    /// This window's own state in the store layer (`fugue_store::WindowState`).
    pub(crate) window_state: Entity<WindowState>,
    /// The app's one host starter; `None` in the demo.
    pub(crate) starter: Option<Entity<HostStart>>,
    pub sidebar_open: bool,
    /// The sidebar width the user chose, in design pixels; `None` is the default.
    pub(crate) sidebar_chosen: Option<f32>,
    /// What the sidebar shows (`sidebar.rs`).
    pub(crate) section: Section,
    /// The slot grid: which slot shows which module, the active and the maximized slot, the sizes.
    pub(crate) grid: GridModel,
    /// The grid as it was when the store last took its sessions; a change the store refuses is taken back to it.
    pub(crate) grid_accepted: GridModel,
    pub(crate) grid_bounds: GridBounds,
    /// The area right of the rail, which the sidebar and the grid share (`grid_motion.rs`).
    pub(crate) area_bounds: GridBounds,
    /// Tracked by the sidebar's island: what is focused under it is in the sidebar.
    pub(crate) sidebar_focus: FocusHandle,
    pub(crate) slot_focus: HashMap<SlotId, SlotFocus>,
    /// While a slot is dragged: the slot under the pointer and the zone the drop would take, only when the model allows it.
    pub(crate) slot_drop: Option<(SlotId, DropZone)>,
    /// Where the grid's keys are routed: the frame's root, so they work with focus anywhere inside the window.
    pub(crate) focus: FocusHandle,
    /// Set when the user opened or focused a slot by a command: the next frame moves the window's focus into it.
    pub(crate) focus_request: bool,
    pub(crate) accounts: Entity<AccountsView>,
    pub(crate) vault_gate: Entity<VaultGateView>,
    pub(crate) vault_slot: Entity<VaultSlotView>,
    pub(crate) inbox: Entity<InboxSlotView>,
    /// The Code slot of this window (`code_slot.rs`).
    pub(crate) code: Entity<CodeSlot>,
    /// The pending count the rail last drew.
    pending_seen: usize,
    pub(crate) tree: Entity<SessionTreeView>,
    /// The Session slot that draws the new-session draft, while one is open.
    pub(crate) draft_slot: Option<SlotId>,
    /// The set of sessions the store was last told to show.
    pub(crate) shown_pushed: Vec<String>,
    /// Set once the first session was shown in the first Session slot.
    pub(crate) first_adopted: bool,
    /// The views of the session panes the store holds, by session id (`session_views.rs`).
    pub(crate) session_views: HashMap<String, SessionViews>,
    /// The session whose subagents the non-persisted `SlotKind::Subagents` slot displays (FUG-555).
    pub(crate) subagents_session: Option<String>,
    /// The pane epoch and this window's shown sessions the views were last built for.
    pub(crate) panes_seen: Option<(u64, Vec<String>)>,
    /// The composer of the new-session draft: one per window.
    pub(crate) draft_composer: Entity<Composer>,
    /// The session a draft just started, until its composer is built and glides down from where the draft's stood.
    pub(crate) arrival: Option<(String, Arrival)>,
    /// The window's saved slot layout (`layout_restore.rs`).
    pub(crate) layout: Entity<LayoutStore>,
    /// The layout change on its way, with what its closed slots still draw (`grid_motion.rs`).
    pub(crate) slot_motion: Option<SlotMotion>,
    /// The slots whose module is changing, with the picture of what leaves (`module_switch.rs`).
    pub(crate) switches: HashMap<SlotId, Switch>,
    pub(crate) switch_number: u64,
    /// Set by a button press: the next frame slides the rail's wash to the active item instead of moving it at once.
    pub(crate) wash_slides: Cell<bool>,
    /// The rail, sidebar and slots fade in when a gate this window drew goes away; a window that drew none shows them
    /// at once (FUG-636).
    pub(crate) reveal: Reveal,
    perf: Option<Rc<RefCell<Perf>>>,
    /// The OS appearance and stored-theme observers (`theme.rs`).
    _theme_subscriptions: Vec<Subscription>,
}

impl AppFrame {
    pub fn new(init: FrameInit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let FrameInit { launched, store, starter, window_id, demo } = init;
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions..."));
        cx.subscribe(&filter, |this, filter, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                // The host filters: the text goes to the store, which reads the tree again.
                let text = filter.read(cx).value().to_string();
                this.store.update(cx, |store, cx| store.set_filter(&text, cx));
                cx.notify();
            }
        })
        .detach();
        let window_state = cx.new(|cx| WindowState::new(window_id, store.clone(), cx));
        cx.observe_in(&store, window, |this, _, window, cx| {
            if this.gated(cx) {
                // A lock keeps nothing of a closed slot, whether or not the window is drawn again.
                this.slot_motion = None;
                this.switches.clear();
                // No leave event comes for a sidebar the gate replaces: its holds end here.
                this.tree.update(cx, |tree, cx| tree.dismiss_card(cx));
            }
            this.adopt_first_session(cx);
            this.try_restore(cx);
            this.sync_sessions(cx);
            this.sync_code(cx);
            this.sync_session_views(window, cx);
            this.mirror_filter(window, cx);
            cx.notify();
        })
        .detach();
        if let Some(starter) = &starter {
            cx.observe(starter, |_, _, cx| cx.notify()).detach();
        }
        cx.subscribe(&window_state, |this, _, event: &SessionRowOpened, cx| {
            this.session_row_opened(&event.session_id, event.beside, cx);
        })
        .detach();
        cx.subscribe(&window_state, |this, _, event: &NewSessionAsked, cx| this.new_session_in(Some(&event.workspace_id), cx)).detach();
        // A draft's first prompt started a session: its slot shows it, and the keyboard follows it into the composer.
        cx.subscribe(&window_state, |this, _, event: &SessionStartedByDraft, cx| this.draft_started(&event.session_id, event.accepted, cx))
            .detach();
        // Sessions the host no longer lists leave the slots of every window.
        cx.subscribe(&store, |this, _, event: &SessionsGone, cx| this.sessions_gone(&event.session_ids, cx)).detach();
        let tree = cx.new(|cx| SessionTreeView::new(store.clone(), window_state.clone(), window, cx));
        let accounts_store = store.read(cx).accounts().clone();
        let accounts = cx.new(|cx| AccountsView::new(accounts_store.clone(), window, cx));
        let vault_store = store.read(cx).vault().clone();
        let vault_gate = cx.new(|cx| VaultGateView::new(vault_store.clone(), window, cx));
        let vault_slot = cx.new(|cx| VaultSlotView::new(vault_store, window, cx));
        let approvals = store.read(cx).approvals().clone();
        // The rail's pending dot follows the real count.
        cx.observe(&approvals, |this, approvals, cx| {
            // A keystroke in an Inbox field changes a draft, not the count: the frame is redrawn only when the count moved.
            let count = approvals.read(cx).pending_count();
            if count != std::mem::replace(&mut this.pending_seen, count) {
                cx.notify();
            }
        })
        .detach();
        let inbox = cx.new(|cx| InboxSlotView::new(store.clone(), window, cx));
        let code = cx.new(|cx| CodeSlot::new(window_id, store.clone(), cx));
        cx.subscribe(&code, |this, _, action: &CodeAction, cx| this.code_asked(action, cx)).detach();
        // A file may have changed while the window was away; unchanged, nothing is sent back.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.code.update(cx, |code, cx| code.reread(cx));
            }
        })
        .detach();
        let draft_store = window_state.read(cx).draft_composer().clone();
        let draft_composer = cx.new(|cx| Composer::new(draft_store, None, window, cx));
        draft_composer.update(cx, |composer, cx| composer.set_accounts(accounts_store, cx));
        let preferences = store.read(cx).preferences().clone();
        let layout = window_state.read(cx).layout().clone();
        let theme_subscriptions = crate::theme::follow(&preferences, window, cx);
        let mut frame = Self {
            filter,
            store,
            window_state,
            starter,
            sidebar_open: true,
            sidebar_chosen: None,
            section: Section::default(),
            grid: GridModel::new(),
            grid_accepted: GridModel::new(),
            grid_bounds: GridBounds::default(),
            area_bounds: GridBounds::default(),
            sidebar_focus: cx.focus_handle(),
            slot_focus: HashMap::new(),
            slot_drop: None,
            focus: cx.focus_handle(),
            focus_request: false,
            accounts,
            vault_gate,
            vault_slot,
            inbox,
            code,
            pending_seen: 0,
            draft_slot: None,
            shown_pushed: Vec::new(),
            // Only the main window opens on the first session; another one starts with an empty Session slot.
            first_adopted: !is_main_window(window_id),
            session_views: HashMap::new(),
            subagents_session: None,
            panes_seen: None,
            draft_composer,
            arrival: None,
            layout,
            slot_motion: None,
            switches: HashMap::new(),
            switch_number: 0,
            wash_slides: Cell::new(false),
            reveal: Reveal::default(),
            tree,
            perf: Perf::from_env(launched, fugue_store::window_pool_index(window_id).unwrap_or(0)),
            _theme_subscriptions: theme_subscriptions,
        };
        frame.watch_layout(cx);
        // A sidebar that is sliding out is still drawn: nothing gets the keyboard back into it.
        cx.on_focus_in(&frame.sidebar_focus, window, |this, window, cx| {
            if !this.sidebar_open {
                window.blur(cx);
            }
        })
        .detach();
        cx.on_focus_lost(window, Self::recover_focus).detach();
        // A window that closes frees its id, so the other windows' New window button may turn on.
        cx.on_release(|this, cx| {
            // What was typed for a session no other window shows is kept, as when a slot is switched.
            let key = this.window_state.read(cx).key();
            for (id, views) in &this.session_views {
                let text = views.composer.read(cx).text(cx);
                this.store.update(cx, |store, _| store.keep_closing_text(key, id, text));
            }
            crate::main_windows::refresh(cx);
        })
        .detach();
        if crate::load::enabled(demo) {
            frame.grid = crate::load::grid(window_id);
            frame.first_adopted = true;
        }
        frame.adopt_first_session(cx);
        frame.sync_sessions(cx);
        frame.sync_session_views(window, cx);
        frame
    }

    /// The rail's choice: show this module in the active slot, or focus the slot that already shows it.
    pub(crate) fn open_kind(&mut self, kind: SlotKind, cx: &mut Context<Self>) {
        if kind == SlotKind::Session {
            self.open_session_module(cx);
            return;
        }
        self.open_kind_in(self.grid.active(), kind, cx);
    }

    /// Opens `kind` in `target` (an Empty slot's button), or focuses the slot that already shows it. Opening
    /// Accounts lets it check the vendors if its last check is old.
    pub(crate) fn open_kind_in(&mut self, target: SlotId, kind: SlotKind, cx: &mut Context<Self>) {
        self.open_with(Place::In(target), kind, None, true, cx);
    }

    fn open_with(&mut self, place: Place, kind: SlotKind, focus: Option<String>, take_focus: bool, cx: &mut Context<Self>) {
        // Behind the vault gate no module opens, so none of them reads or checks anything.
        if self.gated(cx) || !has_view(kind) {
            return;
        }
        let opened = match place {
            Place::In(target) => self.grid.open_kind(target, kind),
            Place::Beside => self.grid.open_beside_active(kind),
        };
        if opened == Opened::Refused {
            return;
        }
        match kind {
            SlotKind::Accounts => self.accounts.update(cx, |view, cx| view.opened(cx)),
            SlotKind::Vault => {
                let workspace = self.vault_workspace(cx);
                self.vault_slot.update(cx, |view, cx| {
                    view.set_workspace(workspace, cx);
                    view.opened(cx);
                });
            }
            SlotKind::Inbox => self.inbox.update(cx, |view, cx| view.opened(focus, cx)),
            SlotKind::Code => self.code_opened(cx),
            _ => {}
        }
        if take_focus {
            self.focus_request = true;
        }
        self.grid_changed(cx);
    }

    /// Opens the Inbox beside what the user is reading (a question's link in the transcript asked for it), on one
    /// request when the link names one. The conversation stays on screen unless the grid is full.
    pub(crate) fn open_inbox(&mut self, focus: Option<String>, cx: &mut Context<Self>) {
        self.open_with(Place::Beside, SlotKind::Inbox, focus, true, cx);
    }

    /// The workspace a new secret can be scoped to: the active slot's session's, else the first one that has an id.
    pub(crate) fn vault_workspace(&self, cx: &App) -> Option<(String, String)> {
        let store = self.store.read(cx);
        let tree = store.tree();
        let own = self.window_state.read(cx).highlighted().and_then(|id| tree.find_session(id)).map(|(ws, _)| ws);
        own.filter(|ws| !ws.id.is_empty())
            .or_else(|| tree.workspaces().iter().find(|ws| !ws.id.is_empty()))
            .map(|ws| (ws.id.clone(), ws.name.clone()))
    }

    /// Cmd/Ctrl+Shift+M: the agent panel of the active slot's composer.
    fn toggle_agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = self.slot_composer(self.grid.active()).cloned() {
            composer.update(cx, |composer, cx| composer.toggle_agent_panel(window, cx));
        }
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        // Behind the vault gate, no view state or layout toggles are permitted.
        if self.gated(cx) {
            return;
        }
        self.sidebar_open = !self.sidebar_open;
        // A card hangs on a row of the sidebar: it does not outlive it.
        self.tree.update(cx, |tree, cx| tree.dismiss_card(cx));
        cx.notify();
    }

    /// The window's content with the perf probe. The window's border and shadow are `Root`'s alone: a second one
    /// stops the pointer's moves before the text selection sees them, so a drag selects nothing (FUG-610).
    pub(crate) fn surface(&self, frame: impl IntoElement) -> Div {
        div().relative().size_full().child(frame).children(self.perf.as_ref().map(perf::probe))
    }
}

impl Render for AppFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, fg) = (t.app_bg, t.fg);

        // A dialog or menu of the Kit layer never stands over the vault gate (FUG-450).
        let gated = self.gated(cx);
        ui_kit::bar_overlays(gated, window, cx);
        if gated {
            return self.render_gate(cx);
        }

        // Opacity only: the rail, sidebar and slots stand where they belong, and take focus and clicks, from the start.
        self.reveal.frame(window, cx);
        let body = h_flex()
            .items_stretch()
            .flex_1()
            .min_h_0()
            .gap(px(GAP))
            .px(px(GAP))
            .pb(px(GAP))
            .child(self.render_rail(window, cx))
            .child(self.render_area(window, cx));

        let frame = crate::palette::frame_actions(v_flex().size_full(), cx)
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &FocusSlot1, _, cx| this.focus_nth(0, cx)))
            .on_action(cx.listener(|this, _: &FocusSlot2, _, cx| this.focus_nth(1, cx)))
            .on_action(cx.listener(|this, _: &FocusSlot3, _, cx| this.focus_nth(2, cx)))
            .on_action(cx.listener(|this, _: &FocusSlot4, _, cx| this.focus_nth(3, cx)))
            .on_action(cx.listener(|this, _: &FocusSlot5, _, cx| this.focus_nth(4, cx)))
            .on_action(cx.listener(|this, _: &FocusSlot6, _, cx| this.focus_nth(5, cx)))
            .on_action(cx.listener(|this, _: &ToggleMaximize, _, cx| this.toggle_maximize(this.grid.active(), cx)))
            .on_action(cx.listener(|this, _: &ToggleAgentPanel, window, cx| this.toggle_agent_panel(window, cx)))
            .on_action(cx.listener(|this, _: &CancelSlotDrag, window, cx| this.cancel_drag(window, cx)))
            .bg(app_bg)
            .text_color(fg)
            .text_size(px(13.0))
            .child(self.render_title_bar(cx))
            .child(body);
        self.surface(frame)
    }
}

#[cfg(test)]
#[path = "frame_reveal_tests.rs"]
mod reveal_tests;
