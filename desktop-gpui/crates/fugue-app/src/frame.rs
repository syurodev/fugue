//! The app frame: the view that lays out the title bar, the rail, the sidebar island and the slot islands,
//! and reads everything it shows from the session store.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use fugue_kit::Tokens;
use fugue_module_accounts::{refresh_action, AccountsView};
use fugue_module_session::{floating, Composer, TranscriptView};
use fugue_store::SessionStore;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Context, Entity, IntoElement, Render, SharedString, Window};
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
}

/// The frame's view state: what the sidebar filter and layout need, nothing more. Sessions, the
/// selection and the connection live in the store.
pub struct AppFrame {
    pub filter: Entity<InputState>,
    pub store: Entity<SessionStore>,
    pub sidebar_open: bool,
    pub module: Module,
    accounts: Entity<AccountsView>,
    transcript: Entity<TranscriptView>,
    composer: Entity<Composer>,
    perf: Option<Rc<RefCell<Perf>>>,
    pub(crate) start: StartState,
    pub(crate) start_task: Option<gpui::Task<()>>,
    /// A restart after the host was lost, waiting out its backoff.
    pub(crate) restart_task: Option<gpui::Task<()>>,
    pub(crate) restarts: usize,
}

impl AppFrame {
    pub fn new(launched: Instant, demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions..."));
        cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let store =
            cx.new(
                |cx| {
                    if demo {
                        SessionStore::demo(sample_data::groups(), ACTIVE_SESSION_ID.into(), cx)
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
        let accounts_store = store.read(cx).accounts().clone();
        let accounts = cx.new(|cx| AccountsView::new(accounts_store, window, cx));
        let model = store.read(cx).transcript().clone();
        let transcript = cx.new(|cx| TranscriptView::new(model.clone(), cx));
        let composer = cx.new(|cx| Composer::new(model, demo, window, cx));
        let mut frame = Self {
            filter,
            store,
            sidebar_open: true,
            module: Module::Session,
            accounts,
            transcript,
            composer,
            perf: Perf::from_env(launched),
            start: StartState::Idle,
            start_task: None,
            restart_task: None,
            restarts: 0,
        };
        if !demo {
            frame.begin_start(cx);
        }
        frame
    }

    /// The rail's choice: show this module in the main slot. Opening Accounts lets it check the vendors if
    /// its last check is old.
    pub(crate) fn open_module(&mut self, module: Module, cx: &mut Context<Self>) {
        self.module = module;
        if module == Module::Accounts {
            self.accounts.update(cx, |view, cx| view.opened(cx));
        }
        cx.notify();
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }
}

impl Render for AppFrame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, fg) = (t.app_bg, t.fg);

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
    /// The first slot is the session: transcript with the composer floating over its bottom edge.
    fn slot_body(&mut self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        if index != 0 {
            return None;
        }
        if self.store.read(cx).is_live() {
            if let Some(screen) = self.render_link_state(cx) {
                return Some(screen);
            }
        }
        if self.module == Module::Accounts {
            return Some(div().flex_1().min_h_0().child(self.accounts.clone()).into_any_element());
        }
        Some(div().relative().flex_1().min_h_0().child(self.transcript.clone()).child(floating(&self.composer)).into_any_element())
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
        let selected = store
            .selected()
            .and_then(|id| store.groups().iter().find_map(|g| g.open.iter().chain(&g.closed).find(|s| &s.id == id).map(|s| (g, s))));
        let (title, subtitle) = match selected {
            Some((group, session)) => (session.title.clone(), group.name.clone()),
            None => ("Session".into(), SharedString::default()),
        };
        vec![PaneView { icon: sample_data::PaneIcon::Session, title, subtitle, body: SharedString::default(), weight: 1.0, extra: None }]
    }

    pub(crate) fn breadcrumb(&self, cx: &App) -> SharedString {
        if self.module == Module::Accounts {
            return "Accounts & Quota".into();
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
