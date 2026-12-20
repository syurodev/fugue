//! `SettingsView`: the pane switcher and the pane under it. It holds only what the screen needs (the active pane,
//! the editor's field, the selector) and reads everything else from the stores. It knows nothing of the window
//! that shows it: the window listens for `SettingsEvent::PaneChanged` to set its title.

use fugue_store::{PreferencesEvent, PreferencesStore, SessionStore, ThemeMode, WorkspaceConfigStore};
use gpui::prelude::*;
use gpui::{div, px, Context, ElementId, Entity, EventEmitter, Render, Subscription, Window};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::select::{SelectEvent, SelectState};
use gpui_component::v_flex;
use ui_kit::{scroll_y, TabItem, Tokens, ToolbarTabs};

use crate::editor::new_editor;
use crate::host::{BackgroundState, HostInfo};
use crate::pane::{remember, remembered, Pane};
use crate::rules::Fingerprint;
use crate::workspaces::{ConfigTab, WorkspaceChoice, WorkspaceSelect};

/// What the window around the view needs to hear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsEvent {
    PaneChanged(Pane),
}

pub struct SettingsView {
    pub(crate) store: Entity<SessionStore>,
    pub(crate) preferences: Entity<PreferencesStore>,
    pub(crate) config: Entity<WorkspaceConfigStore>,
    pub(crate) pane: Pane,
    pub(crate) tab: ConfigTab,
    pub(crate) select: Entity<WorkspaceSelect>,
    /// The entries the selector was last given, to set its items only when the list changed.
    pub(crate) choices: Vec<WorkspaceChoice>,
    pub(crate) editor: Entity<TextareaState>,
    /// What the editor last took from the host, and the generation and workspace that text was for.
    pub(crate) baseline: Fingerprint,
    pub(crate) seen_generation: u64,
    pub(crate) shown_workspace: Option<String>,
    /// Reload was pressed: the next replacement of the host's copy overwrites a draft.
    pub(crate) force_replace: bool,
    pub(crate) host: HostInfo,
    pub(crate) background: BackgroundState,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    /// Opens on the pane remembered for this process, and reads the preferences and the workspaces: the host has no
    /// topic for them, so the screen asks when it opens (the stores read again after a write and a reconnect).
    pub fn new(store: Entity<SessionStore>, host: HostInfo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let preferences = store.read(cx).preferences().clone();
        let config = store.read(cx).workspace_config().clone();
        let select = cx.new(|cx| SelectState::new(Vec::<WorkspaceChoice>::new(), None, window, cx));
        let editor = new_editor(window, cx);
        let background = BackgroundState::read(host.background.as_ref());

        let subscriptions = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.observe(&preferences, |_, _, cx| cx.notify()),
            cx.subscribe_in(&preferences, window, |this, _, event: &PreferencesEvent, window, cx| {
                if matches!(event, PreferencesEvent::Settled { ok: true }) {
                    this.apply_theme(window, cx);
                }
            }),
            cx.observe_in(&config, window, |this, _, window, cx| {
                this.sync_workspaces(window, cx);
                this.sync_editor(window, cx);
                cx.notify();
            }),
            cx.subscribe_in(&select, window, |this, _, event: &SelectEvent<Vec<WorkspaceChoice>>, _, cx| {
                let SelectEvent::Confirm(Some(id)) = event else { return };
                this.config.update(cx, |store, cx| store.select(id, cx));
            }),
            cx.subscribe(&editor, |this, _, event: &InputEvent, cx| this.editor_events(event, cx)),
        ];

        let mut this = Self {
            store,
            preferences: preferences.clone(),
            config: config.clone(),
            pane: remembered(cx),
            tab: ConfigTab::Effective,
            select,
            choices: Vec::new(),
            editor,
            baseline: Fingerprint::of(""),
            seen_generation: 0,
            shown_workspace: None,
            force_replace: false,
            host,
            background,
            _subscriptions: subscriptions,
        };
        preferences.update(cx, |store, cx| store.load(cx));
        config.update(cx, |store, cx| store.open(cx));
        this.sync_workspaces(window, cx);
        this.sync_editor(window, cx);
        this
    }

    pub fn pane(&self) -> Pane {
        self.pane
    }

    /// Shows the Raw TOML editor of the chosen workspace instead of its effective values.
    pub fn show_raw_toml(&mut self, cx: &mut Context<Self>) {
        self.tab = ConfigTab::Raw;
        cx.notify();
    }

    pub fn set_pane(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if self.pane == pane {
            return;
        }
        self.pane = pane;
        remember(pane, cx);
        cx.emit(SettingsEvent::PaneChanged(pane));
        cx.notify();
    }

    /// A theme that was stored takes effect at once; System follows the window's own appearance.
    fn apply_theme(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(mode) = self.preferences.read(cx).state().theme_mode() else { return };
        let kit = match mode {
            ThemeMode::Light => gpui_component::ThemeMode::Light,
            ThemeMode::Dark => gpui_component::ThemeMode::Dark,
            ThemeMode::System => window.appearance().into(),
        };
        ui_kit::apply(kit, cx);
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (canvas, fg, border) = (t.canvas_bg, t.fg, t.border_subtle);
        let view = cx.entity();
        let tabs = ToolbarTabs::new(
            "settings-panes",
            Pane::ALL.map(|pane| TabItem::new(pane, ElementId::from(pane.id()), pane.title()).icon(pane.icon())),
            self.pane,
            move |pane, _, cx| {
                let pane = *pane;
                view.update(cx, |this, cx| this.set_pane(pane, cx));
            },
        );
        let body = match self.pane {
            Pane::General => self.general(cx),
            Pane::Workspaces => self.workspaces(cx),
            Pane::Host => self.host_pane(cx),
        };
        v_flex()
            .size_full()
            .bg(canvas)
            .text_color(fg)
            .text_size(px(13.0))
            .child(div().w_full().flex().justify_center().px_4().pt_3().pb_3().child(tabs))
            .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(border))
            .child(
                div().flex_1().min_h_0().child(
                    scroll_y("settings-body", window.viewport_size().height)
                        .child(v_flex().w_full().max_w(px(640.0)).mx_auto().p_5().child(body)),
                ),
            )
    }
}
