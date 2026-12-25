//! The banner of a stopped session (FUG-558): the host's words for why it stopped and what to do, and Resume, New session
//! and Close. It is a calm inline block above the composer, not a dialog and not a toast: a stopped session is a normal
//! state, so it uses the info tone and no alarm colour. The rules (when it shows, what is offered, the pending state and
//! the one write at a time) live in `fugue-store`; this file draws them.
//!
//! The banner and its failure line fold in and out (FUG-635). What leaves takes no press and no key; a session read
//! already stopped shows as it is; a locked vault or another session drops what is departing.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, Context, Entity, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use std::time::Duration;
use ui_kit::{
    button, fold, fold_room, Banner, BannerTone, ButtonKind, ControlSize, Opening, Retained, COMPOSER_GAP, COMPOSER_MAX_W, GUTTER,
};

use crate::composer::Composer;
use fugue_store::{failure_text, ComposerOp, ComposerState, ComposerStore};
use ui_kit::px;

/// The space under each block. It is part of the block, so it folds away with it.
const ROW_GAP: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Notice,
    Error,
}

/// One block as last drawn.
pub(crate) enum Shown {
    Notice { title: String, message: String, resumable: bool, closable: bool, busy: bool, pending: bool },
    Error(SharedString),
}

pub(crate) struct BannerMotion {
    rows: Retained<Part, Shown>,
    /// The key of the composer's target these rows are of.
    key: Option<String>,
    /// The host's state has been read once: what appears after that folds in.
    seeded: bool,
    /// The departed blocks a timer already waits for.
    expiring: Vec<Part>,
}

impl Default for BannerMotion {
    fn default() -> Self {
        Self { rows: Retained::lasting(Opening::NOTICE), key: None, seeded: false, expiring: Vec::new() }
    }
}

fn blocks(st: &ComposerState) -> Vec<(Part, Shown)> {
    let mut out = Vec::new();
    if let Some(notice) = st.stopped_notice() {
        let pending = st.busy_with(ComposerOp::Resume);
        // While a resume runs the host's own line takes the place of why it stopped, so the text keeps its length and the banner
        // its height.
        let first = if pending && !notice.resuming_hint.is_empty() { &notice.resuming_hint } else { &notice.reason };
        let message = [first.as_str(), notice.next.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
        let (title, resumable, closable, busy) = (notice.title.clone(), st.resumable(), st.closable(), st.busy());
        out.push((Part::Notice, Shown::Notice { title, message, resumable, closable, busy, pending }));
    }
    if let Some((code, line)) = st.banner_error() {
        // The host's own sentence when it sent one; else the client's words for the code.
        let text: SharedString = line.map_or_else(|| failure_text(code).into(), |line| line.to_owned().into());
        out.push((Part::Error, Shown::Error(text)));
    }
    out
}

impl BannerMotion {
    fn take(&mut self, st: &ComposerState) {
        let key = st.key();
        if self.key != key {
            *self = Self { key, ..Self::default() };
        }
        if self.seeded {
            self.rows.update(blocks(st));
        } else if st.host().is_some() {
            self.seeded = true;
            self.rows.seed(blocks(st));
        }
    }

    /// Looks at the store after it changed. The blocks that just left are returned with how long their fold may take.
    fn follow(&mut self, store: &ComposerStore) -> Option<(Vec<Part>, Duration)> {
        if store.vault_locked() {
            *self = Self::default();
            return None;
        }
        let now = blocks(store.state());
        let listed = |part: &Part| now.iter().any(|(p, _)| p == part);
        let gone: Vec<Part> = self.rows.keys().filter(|p| !listed(p) && !self.expiring.contains(p)).copied().collect();
        if gone.is_empty() {
            return None;
        }
        self.expiring.extend(gone.iter().copied());
        Some((gone, self.rows.expiry()))
    }

    fn expire(&mut self, gone: &[Part], st: &ComposerState) {
        let now = blocks(st);
        self.rows.retain(|part| !gone.contains(part) || now.iter().any(|(p, _)| p == part));
        self.expiring.retain(|part| !gone.contains(part));
    }
}

type NewSession = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The banner of the open session, or `None` when there is nothing to draw: the session runs, or its stop is quiet (Send resumes
/// it) and nothing failed. A failed Resume or Close is drawn even for a quiet stop (the header's Resume starts one), as a slim
/// danger banner on its own. `on_new_session` is the frame's: it opens a new session like this one.
pub fn stopped_banner(
    composer: &Entity<Composer>,
    on_new_session: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    composer.update(cx, |composer, cx| composer.banner(Box::new(on_new_session), window, cx))
}

impl Composer {
    /// Starts the timer of the blocks that just left the banner, so they are dropped where no frame is drawn.
    pub(crate) fn follow_banner(&mut self, cx: &mut Context<Self>) {
        let Some((gone, after)) = self.banner.follow(self.store.read(cx)) else { return };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| {
                this.banner.expire(&gone, this.store.read(cx).state());
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn banner(&mut self, on_new_session: NewSession, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.clone();
        self.banner.take(store.read(cx).state());
        let rows = self.banner.rows.sample(window, cx);
        if rows.is_empty() {
            return None;
        }
        let room = rows.iter().map(|(held, u)| if held.present { 1.0 } else { fold_room(*u, cx) }).fold(0.0, f32::max);
        let mut on_new_session = Some(on_new_session);
        let blocks: Vec<AnyElement> = rows
            .into_iter()
            .map(|(held, u)| {
                let live = held.present;
                let banner = match &held.value {
                    Shown::Error(text) => {
                        let dismiss = store.clone();
                        Banner::new(BannerTone::Danger, text.clone())
                            .action("stopped-dismiss-error", "Dismiss", move |_, _, cx| {
                                dismiss.update(cx, |s, cx| s.dismiss_banner_error(cx));
                            })
                            .inert(!live)
                    }
                    notice => info_banner(&store, notice, on_new_session.take().filter(|_| live)),
                };
                let row = div()
                    .relative()
                    .w_full()
                    .pb(px(ROW_GAP))
                    .child(banner)
                    .when(!live, |el| el.child(div().absolute().top_0().left_0().size_full().occlude()));
                let name = if held.key == Part::Notice { "stopped-notice" } else { "stopped-error" };
                div().w_full().debug_selector(move || name.into()).child(fold(row, u, &held.natural, cx)).into_any_element()
            })
            .collect();
        Some(
            div()
                .flex_shrink_0()
                .px(px(GUTTER))
                .pb(px((COMPOSER_GAP - ROW_GAP) * room))
                .flex()
                .justify_center()
                .child(v_flex().w_full().max_w(px(COMPOSER_MAX_W)).children(blocks))
                .into_any_element(),
        )
    }
}

/// `on_new_session` is `None` for a banner that is leaving: none of its buttons does anything.
fn info_banner(store: &Entity<ComposerStore>, shown: &Shown, on_new_session: Option<NewSession>) -> Banner {
    let Shown::Notice { title, message, resumable, closable, busy, pending } = shown else {
        return Banner::new(BannerTone::Info, "");
    };
    let live = on_new_session.is_some();
    let off = *busy || !live;

    let mut actions = h_flex().flex_wrap().gap_2();
    if *resumable {
        let resume = store.clone();
        actions = actions.child(
            button("stopped-resume", "Resume", ButtonKind::Primary, ControlSize::Compact)
                .disabled(off)
                .loading(*pending)
                .tab_stop(live)
                .when(live, |el| el.on_click(move |_, _, cx| resume.update(cx, |s, cx| s.resume(cx)))),
        );
    }
    let new_session = button("stopped-new-session", "New session", ButtonKind::Secondary, ControlSize::Compact).disabled(off);
    actions = actions.child(match on_new_session {
        Some(open) => new_session.on_click(open),
        None => new_session.tab_stop(false),
    });
    if *closable {
        let close = store.clone();
        actions = actions.child(
            button("stopped-close", "Close", ButtonKind::Secondary, ControlSize::Compact)
                .disabled(off)
                .tab_stop(live)
                .when(live, |el| el.on_click(move |_, _, cx| close.update(cx, |s, cx| s.close_session(cx)))),
        );
    }
    let mut banner = Banner::new(BannerTone::Info, message.clone()).trailing(actions);
    if !title.is_empty() {
        banner = banner.title(title.clone());
    }
    banner
}

/// The slot header's Resume: shown only while the session is stopped and the host says it can resume; disabled while a write runs.
pub fn header_resume(composer: &Entity<Composer>, cx: &App) -> Option<AnyElement> {
    let store = composer.read(cx).store.clone();
    let st = store.read(cx).state();
    if !st.resumable() {
        return None;
    }
    let pending = st.busy_with(ComposerOp::Resume);
    let busy = st.busy();
    Some(
        button("header-resume", "Resume", ButtonKind::Ghost, ControlSize::Compact)
            .disabled(busy)
            .loading(pending)
            .on_click(move |_, _, cx| store.update(cx, |s, cx| s.resume(cx)))
            .into_any_element(),
    )
}
