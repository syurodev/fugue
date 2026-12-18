//! Spike: the Fugue app frame (title bar, rail, sidebar island, slot islands) in GPUI + GPUI Kit. It
//! reads real sessions and transcripts from a running `fugue serve` (read-only), or with `FUGUE_DEMO=1`
//! shows the synthetic 10,000-item transcript. See `desktop-gpui/README.md`.

mod age;
mod composer;
mod host_ui;
mod hostlink;
mod link_view;
mod perf;
mod rail;
mod sample_data;
mod session_list;
mod sidebar;
mod slot;
mod theme;
mod title_bar;
mod transcript;
mod widgets;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    actions, div, px, size, AnyElement, App, Bounds, Context, Div, Entity, IntoElement, KeyBinding, Render, SharedString, Task, Window,
    WindowBounds, WindowDecorations, WindowOptions,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, window_border, Root, Theme, ThemeMode, TitleBar};

use crate::composer::Composer;
use crate::hostlink::{Handle, LinkState};
use crate::perf::Perf;
use crate::sample_data::{ACTIVE_SESSION_ID, PANES};
use crate::session_list::GroupVm;
use crate::slot::PaneView;
use crate::theme::{Tokens, RADIUS_ISLAND};
use crate::transcript::Transcript;

actions!(fugue, [ToggleTheme]);

/// The frame's view state: what the sidebar filter and selection need, nothing more.
pub struct AppFrame {
    pub filter: Entity<InputState>,
    pub selected_session: Option<SharedString>,
    /// Sessions grouped by workspace: the sample in demo mode, the host's list otherwise.
    pub groups: Vec<GroupVm>,
    /// Workspaces whose `Closed` fold the user opened.
    pub fold_open: HashSet<SharedString>,
    /// `None` in demo mode, where the app does not connect.
    pub host: Option<Handle>,
    pub link: LinkState,
    _bridge: Option<Task<()>>,
    pub sidebar_open: bool,
    pub transcript: Entity<Transcript>,
    pub composer: Entity<Composer>,
    perf: Option<Rc<RefCell<Perf>>>,
}

impl AppFrame {
    fn new(launched: Instant, demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions..."));
        cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let link = (!demo).then(|| hostlink::spawn().map_err(|err| eprintln!("could not start the host link: {err}")));
        let (host, updates) = match link {
            Some(Ok((handle, updates))) => (Some(handle), Some(updates)),
            Some(Err(())) => (Some(Handle::closed()), None),
            None => (None, None),
        };
        let transcript = cx.new(|cx| match &host {
            Some(handle) => Transcript::live(handle.clone(), cx),
            None => Transcript::demo(cx),
        });
        let composer = cx.new(|cx| Composer::new(transcript.clone(), demo, window, cx));
        let failed = host.is_some() && updates.is_none();
        Self {
            filter,
            selected_session: demo.then(|| ACTIVE_SESSION_ID.into()),
            groups: if demo { session_list::demo() } else { Vec::new() },
            fold_open: HashSet::new(),
            link: if failed { LinkState::Disconnected } else { LinkState::Connecting },
            _bridge: updates.map(|updates| Self::watch(updates, cx)),
            host,
            sidebar_open: true,
            transcript,
            composer,
            perf: Perf::from_env(launched),
        }
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }
}

/// The shared island surface: `rounded-xl border border-border-subtle bg-canvas-bg`.
pub(crate) fn island(cx: &App) -> Div {
    let t = Tokens::of(cx);
    v_flex().h_full().min_h_0().overflow_hidden().rounded(px(RADIUS_ISLAND)).border_1().border_color(t.border_subtle).bg(t.canvas_bg)
}

impl Render for AppFrame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, fg) = (t.app_bg, t.fg);

        let body = h_flex().items_stretch().flex_1().min_h_0().gap_1().px_1().pb_1().child(self.render_rail(cx)).child(
            h_flex().items_stretch().flex_1().min_w_0().gap_1().when(self.sidebar_open, |el| el.child(self.render_sidebar(cx))).child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .children(self.panes().iter().enumerate().map(|(i, pane)| slot::slot(i, pane, self.slot_body(i, cx), cx))),
            ),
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
        if self.host.is_some() {
            if let Some(screen) = self.render_link_state(cx) {
                return Some(screen);
            }
        }
        Some(
            div().relative().flex_1().min_h_0().child(self.transcript.clone()).child(composer::floating(&self.composer)).into_any_element(),
        )
    }

    /// The demo opens the two sample panes; a connected app shows the selected session in one slot.
    fn panes(&self) -> Vec<PaneView> {
        if self.host.is_none() {
            return PANES
                .iter()
                .map(|p| PaneView {
                    icon: p.icon,
                    title: p.title.into(),
                    subtitle: p.subtitle.into(),
                    body: p.body.into(),
                    weight: p.weight,
                })
                .collect();
        }
        let selected = self
            .selected_session
            .as_ref()
            .and_then(|id| self.groups.iter().find_map(|g| g.open.iter().chain(&g.closed).find(|s| &s.id == id).map(|s| (g, s))));
        let (title, subtitle) = match selected {
            Some((group, session)) => (session.title.clone(), group.name.clone()),
            None => ("Session".into(), SharedString::default()),
        };
        vec![PaneView { icon: sample_data::PaneIcon::Session, title, subtitle, body: SharedString::default(), weight: 1.0 }]
    }

    pub(crate) fn breadcrumb(&self) -> SharedString {
        if self.host.is_none() {
            return sample_data::WINDOW_TITLE.into();
        }
        match self.panes().into_iter().next() {
            Some(pane) if !pane.subtitle.is_empty() => format!("{} / {}", pane.subtitle, pane.title).into(),
            _ => "Fugue".into(),
        }
    }
}

fn initial_mode(cx: &App) -> ThemeMode {
    match std::env::var("FUGUE_THEME").as_deref() {
        Ok("dark") => ThemeMode::Dark,
        Ok("light") => ThemeMode::Light,
        _ => cx.window_appearance().into(),
    }
}

/// Reads a boolean switch: `1/true/yes/on` or `0/false/no/off`, case-insensitive. Unset gives `default`;
/// any other value warns once on stderr and also gives `default`.
pub fn env_flag(name: &str, default: bool) -> bool {
    let Ok(raw) = std::env::var(name) else { return default };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => {
            eprintln!("{name}={raw:?} is not a boolean (use 1/true/yes/on or 0/false/no/off); using the default {default}");
            default
        }
    }
}

fn main() {
    let launched = Instant::now();
    // Synthetic data and no connection, for look-and-feel and perf runs (FUG-380).
    let demo = env_flag("FUGUE_DEMO", false);
    gpui_platform::application().with_assets(gpui_kit_assets::AllAssets).run(move |cx| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        theme::apply(initial_mode(cx), cx);

        let toggle_keys = if cfg!(target_os = "macos") { "cmd-shift-l" } else { "ctrl-shift-l" };
        cx.bind_keys([KeyBinding::new(toggle_keys, ToggleTheme, None)]);
        cx.on_action(|_: &ToggleTheme, cx| {
            let next = if Theme::global(cx).is_dark() { ThemeMode::Light } else { ThemeMode::Dark };
            theme::apply(next, cx);
        });

        let bounds = Bounds::centered(None, size(px(1520.0), px(980.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(960.0), px(600.0))),
            window_decorations: Some(WindowDecorations::Client),
            ..TitleBar::window_options()
        };
        cx.open_window(options, move |window, cx| {
            window.set_window_title("Fugue");
            let frame = cx.new(|cx| AppFrame::new(launched, demo, window, cx));
            cx.new(|cx| Root::new(frame, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
