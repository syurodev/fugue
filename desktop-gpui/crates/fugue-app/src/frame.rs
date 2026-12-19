//! The app frame: the view that lays out the title bar, the rail, the sidebar island and the slot islands,
//! and reads everything it shows from the session store.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use fugue_kit::Tokens;
use fugue_module_accounts::{refresh_action, AccountsView};
use fugue_module_session::{centered, docked, Composer, InboxSlotView, SessionTreeView, TranscriptEvent, TranscriptView};
use fugue_module_vault::{VaultGateView, VaultSlotView};
use fugue_store::SessionStore;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Context, Entity, IntoElement, Render, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, window_border};

use crate::host_start::StartState;
use crate::perf::{self, Perf};
use crate::sample_data::{self, ACTIVE_SESSION_ID, PANES};
use crate::slot::{self, PaneView};

/// The module the main slot shows. The rail picks it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Module {
    Session,
    Accounts,
    Vault,
    Inbox,
}

/// The frame's view state: what the sidebar filter and layout need, nothing more. Sessions, the
/// selection and the connection live in the store.
pub struct AppFrame {
    pub filter: Entity<InputState>,
    pub store: Entity<SessionStore>,
    pub sidebar_open: bool,
    pub module: Module,
    accounts: Entity<AccountsView>,
    vault_gate: Entity<VaultGateView>,
    vault_slot: Entity<VaultSlotView>,
    inbox: Entity<InboxSlotView>,
    /// The pending count the rail last drew.
    pending_seen: usize,
    pub(crate) tree: Entity<SessionTreeView>,
    transcript: Entity<TranscriptView>,
    composer: Entity<Composer>,
    perf: Option<Rc<RefCell<Perf>>>,
    pub(crate) start: StartState,
    pub(crate) start_task: Option<gpui::Task<()>>,
    /// A restart after the host was lost, waiting out its backoff.
    pub(crate) restart_task: Option<gpui::Task<()>>,
    pub(crate) restarts: usize,
    /// Keeps the live OS appearance observer alive while `FUGUE_THEME` is not explicitly pinned.
    _appearance_subscription: Option<Subscription>,
}

impl AppFrame {
    pub fn new(launched: Instant, demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let store =
            cx.new(
                |cx| {
                    if demo {
                        SessionStore::demo(sample_data::workspaces(), ACTIVE_SESSION_ID, cx)
                    } else {
                        SessionStore::connect(cx)
                    }
                },
            );
        cx.observe(&store, |this, _, cx| {
            this.watch_link(cx);
            cx.notify();
        })
        .detach();
        let tree = cx.new(|cx| SessionTreeView::new(store.clone(), cx));
        let accounts_store = store.read(cx).accounts().clone();
        let accounts = cx.new(|cx| AccountsView::new(accounts_store, window, cx));
        let vault_store = store.read(cx).vault().clone();
        let vault_gate = cx.new(|cx| VaultGateView::new(vault_store.clone(), window, cx));
        let vault_slot = cx.new(|cx| VaultSlotView::new(vault_store, window, cx));
        let model = store.read(cx).transcript().clone();
        let approvals = store.read(cx).approvals().clone();
        let transcript = cx.new(|cx| TranscriptView::new(model.clone(), approvals.clone(), cx));
        cx.subscribe(&transcript, |this, _, event: &TranscriptEvent, cx| {
            let TranscriptEvent::OpenInbox(request_id) = event;
            this.open_inbox(Some(request_id.clone()), cx);
        })
        .detach();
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
        let composer_store = store.read(cx).composer().clone();
        let composer = cx.new(|cx| Composer::new(composer_store, model, window, cx));
        // Only follow live OS appearance switches when FUGUE_THEME is not explicitly set.
        // Manual ToggleTheme (Cmd+Shift+L) only updates GPUI's theme palette and does not re-trigger
        // this observer, so it stays in effect until the next OS appearance change.
        let appearance_subscription = crate::theme_from_env()
            .is_none()
            .then(|| window.observe_window_appearance(|window, cx| fugue_kit::apply(window.appearance().into(), cx)));
        let mut frame = Self {
            filter,
            store,
            sidebar_open: true,
            module: Module::Session,
            accounts,
            vault_gate,
            vault_slot,
            inbox,
            pending_seen: 0,
            transcript,
            composer,
            tree,
            perf: Perf::from_env(launched),
            start: StartState::Idle,
            start_task: None,
            restart_task: None,
            restarts: 0,
            _appearance_subscription: appearance_subscription,
        };
        if !demo {
            frame.begin_start(cx);
        }
        frame
    }

    /// The rail's choice: show this module in the main slot. Opening Accounts lets it check the vendors if
    /// its last check is old.
    pub(crate) fn open_module(&mut self, module: Module, cx: &mut Context<Self>) {
        // Behind the vault gate no module opens, so none of them reads or checks anything.
        if self.gated(cx) {
            return;
        }
        self.module = module;
        match module {
            Module::Accounts => self.accounts.update(cx, |view, cx| view.opened(cx)),
            Module::Vault => {
                let workspace = self.vault_workspace(cx);
                self.vault_slot.update(cx, |view, cx| {
                    view.set_workspace(workspace, cx);
                    view.opened(cx);
                });
            }
            Module::Inbox => self.inbox.update(cx, |view, cx| view.opened(None, cx)),
            Module::Session => {}
        }
        cx.notify();
    }

    /// Opens the Inbox, on one request when a question's link asked for it.
    pub(crate) fn open_inbox(&mut self, focus: Option<String>, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        self.module = Module::Inbox;
        self.inbox.update(cx, |view, cx| view.opened(focus, cx));
        cx.notify();
    }

    /// True while the vault stands in front of the app: a real host whose vault is not known to be unlocked. It
    /// does not look at the connection, so a lost link with a locked or unread vault is still closed; the gate
    /// draws the link-state screen in its own place while the link is down.
    pub(crate) fn gated(&self, cx: &App) -> bool {
        let store = self.store.read(cx);
        store.is_live() && store.vault_blocks(cx)
    }

    /// The workspace a new secret can be scoped to: the selected session's, else the first one that has an id.
    fn vault_workspace(&self, cx: &App) -> Option<(String, String)> {
        let store = self.store.read(cx);
        let tree = store.tree();
        let own = store.selected().and_then(|id| tree.find_session(id)).map(|(ws, _)| ws);
        own.filter(|ws| !ws.id.is_empty())
            .or_else(|| tree.workspaces().iter().find(|ws| !ws.id.is_empty()))
            .map(|ws| (ws.id.clone(), ws.name.clone()))
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        // Behind the vault gate, no view state or layout toggles are permitted.
        if self.gated(cx) {
            return;
        }
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }
}

impl Render for AppFrame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, fg) = (t.app_bg, t.fg);

        if self.gated(cx) {
            // The vault is not unlocked: only the title bar and the gate are drawn. No rail, sidebar or slot exists
            // to click, and no module view is built or asked to open.
            // While the link is down the gate is replaced by the link-state screen, so the vault form is not drawn
            // over a connection that cannot carry it, and nothing of the app shows through.
            let content = self.render_link_state(cx).unwrap_or_else(|| self.vault_gate.clone().into_any_element());
            let island = fugue_kit::island(cx).flex_1().min_w_0().child(content);
            let body = h_flex().items_stretch().flex_1().min_h_0().px_1().pb_1().child(island);
            let frame = v_flex().size_full().bg(app_bg).text_color(fg).text_size(px(13.0)).child(self.render_title_bar(cx)).child(body);
            return window_border().child(frame).children(self.perf.as_ref().map(perf::probe));
        }

        let mut panes = self.panes(cx);
        let slots: Vec<_> = panes.iter_mut().enumerate().map(|(i, pane)| slot::slot(i, pane, self.slot_body(i, cx), cx)).collect();
        let body = h_flex().items_stretch().flex_1().min_h_0().gap_1().px_1().pb_1().child(self.render_rail(cx)).child(
            h_flex()
                .items_stretch()
                .flex_1()
                .min_w_0()
                .gap_1()
                .when(self.sidebar_open, |el| el.child(self.render_sidebar(cx)))
                .child(h_flex().items_stretch().flex_1().min_w_0().gap_1().children(slots)),
        );

        let frame = v_flex().size_full().bg(app_bg).text_color(fg).text_size(px(13.0)).child(self.render_title_bar(cx)).child(body);
        window_border().child(frame).children(self.perf.as_ref().map(perf::probe))
    }
}

impl AppFrame {
    /// The first slot is the session: transcript with the composer docked under it.
    fn slot_body(&mut self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        if index != 0 {
            return None;
        }
        if self.store.read(cx).is_live() {
            if let Some(screen) = self.render_link_state(cx) {
                return Some(screen);
            }
        }
        match self.module {
            Module::Accounts => return Some(div().flex_1().min_h_0().child(self.accounts.clone()).into_any_element()),
            Module::Vault => return Some(div().flex_1().min_h_0().child(self.vault_slot.clone()).into_any_element()),
            Module::Inbox => return Some(div().flex_1().min_h_0().child(self.inbox.clone()).into_any_element()),
            Module::Session => {}
        }
        // A new session has no transcript: its composer stands in the middle, under the workspace's name.
        if let Some(workspace) = self.store.read(cx).draft() {
            let name = self.store.read(cx).tree().workspaces().iter().find(|ws| ws.id == workspace).map(|ws| ws.name.clone());
            let name = name.unwrap_or_default();
            return Some(div().flex_1().min_h_0().child(centered("New session", name, &self.composer, cx)).into_any_element());
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(div().flex_1().min_h_0().child(self.transcript.clone()))
                .child(docked(&self.composer))
                .into_any_element(),
        )
    }

    /// The demo opens the two sample panes; a connected app shows the selected session in one slot.
    fn panes(&self, cx: &App) -> Vec<PaneView> {
        let store = self.store.read(cx);
        if self.module == Module::Accounts {
            return vec![PaneView {
                icon: sample_data::PaneIcon::Accounts,
                title: "Accounts & Quota".into(),
                subtitle: SharedString::default(),
                body: SharedString::default(),
                weight: 1.0,
                extra: Some(refresh_action(store.accounts(), cx).into_any_element()),
            }];
        }
        if self.module == Module::Inbox {
            return vec![PaneView {
                icon: sample_data::PaneIcon::Inbox,
                title: "Inbox & Approvals".into(),
                subtitle: SharedString::default(),
                body: SharedString::default(),
                weight: 1.0,
                extra: None,
            }];
        }
        if self.module == Module::Vault {
            return vec![PaneView {
                icon: sample_data::PaneIcon::Vault,
                title: "Vault & Secrets".into(),
                subtitle: SharedString::default(),
                body: SharedString::default(),
                weight: 1.0,
                extra: None,
            }];
        }
        if !store.is_live() {
            return PANES
                .iter()
                .map(|p| PaneView {
                    icon: p.icon,
                    title: p.title.into(),
                    subtitle: p.subtitle.into(),
                    body: p.body.into(),
                    weight: p.weight,
                    extra: None,
                })
                .collect();
        }
        if let Some(workspace) = store.draft() {
            let name = store.tree().workspaces().iter().find(|ws| ws.id == workspace).map(|ws| ws.name.clone()).unwrap_or_default();
            return vec![PaneView {
                icon: sample_data::PaneIcon::Session,
                title: "New session".into(),
                subtitle: name.into(),
                body: SharedString::default(),
                weight: 1.0,
                extra: None,
            }];
        }
        let selected = store.selected().and_then(|id| store.tree().find_session(id));
        let (title, subtitle) = match selected {
            Some((ws, row)) => (row.title.clone().into(), ws.name.clone().into()),
            None => ("Session".into(), SharedString::default()),
        };
        vec![PaneView { icon: sample_data::PaneIcon::Session, title, subtitle, body: SharedString::default(), weight: 1.0, extra: None }]
    }

    pub(crate) fn breadcrumb(&self, cx: &App) -> SharedString {
        // Behind the gate the title names no module, session or workspace.
        if self.gated(cx) {
            return "Fugue".into();
        }
        if self.module == Module::Accounts {
            return "Accounts & Quota".into();
        }
        if self.module == Module::Vault {
            return "Vault & Secrets".into();
        }
        if self.module == Module::Inbox {
            return "Inbox & Approvals".into();
        }
        if !self.store.read(cx).is_live() {
            return sample_data::WINDOW_TITLE.into();
        }
        match self.panes(cx).into_iter().next() {
            Some(pane) if !pane.subtitle.is_empty() => format!("{} / {}", pane.subtitle, pane.title).into(),
            _ => "Fugue".into(),
        }
    }
}
