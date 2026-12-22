//! The banner of a stopped session (FUG-558): the host's words for why it stopped and what to do, and Resume, New session
//! and Close. It is a calm inline block above the composer, not a dialog and not a toast: a stopped session is a normal
//! state, so it uses the info tone and no alarm colour. The rules (when it shows, what is offered, the pending state and
//! the one write at a time) live in `fugue-store`; this file draws them.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, Entity, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use ui_kit::{button, Banner, BannerTone, ButtonKind, ControlSize, COMPOSER_GAP, COMPOSER_MAX_W, GUTTER};

use crate::composer::Composer;
use fugue_store::{failure_text, ComposerOp, ComposerStore, StoppedNotice};
use ui_kit::px;

/// The banner of the open session, or `None` when there is nothing to draw: the session runs, or its stop is quiet (Send resumes
/// it) and nothing failed. A failed Resume or Close is drawn even for a quiet stop (the header's Resume starts one), as a slim
/// danger banner on its own. `on_new_session` is the frame's: it opens a new session like this one.
pub fn stopped_banner(
    composer: &Entity<Composer>,
    on_new_session: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let store = composer.read(cx).store.clone();
    let st = store.read(cx).state();
    let mut block = v_flex().w_full().gap_1();
    if let Some(notice) = st.stopped_notice() {
        block = block.child(info_banner(&store, notice, on_new_session, cx));
    }
    if let Some((code, line)) = st.banner_error() {
        // The host's own sentence when it sent one; else the client's words for the code.
        let text: SharedString = line.map_or_else(|| failure_text(code).into(), |line| line.to_owned().into());
        let dismiss = store.clone();
        block = block.child(Banner::new(BannerTone::Danger, text).action("stopped-dismiss-error", "Dismiss", move |_, _, cx| {
            dismiss.update(cx, |s, cx| s.dismiss_banner_error(cx));
        }));
    }
    if st.stopped_notice().is_none() && st.banner_error().is_none() {
        return None;
    }
    Some(
        div()
            .flex_shrink_0()
            .px(px(GUTTER))
            .pb(px(COMPOSER_GAP))
            .flex()
            .justify_center()
            .child(div().w_full().max_w(px(COMPOSER_MAX_W)).child(block))
            .into_any_element(),
    )
}

fn info_banner(
    store: &Entity<ComposerStore>,
    notice: &StoppedNotice,
    on_new_session: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Banner {
    let st = store.read(cx).state();
    let pending = st.busy_with(ComposerOp::Resume);
    let busy = st.busy();
    // While a resume runs the host's own line takes the place of why it stopped, so the text keeps its length and the banner its height.
    let first = if pending && !notice.resuming_hint.is_empty() { &notice.resuming_hint } else { &notice.reason };
    let message = [first.as_str(), notice.next.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");

    let mut actions = h_flex().flex_wrap().gap_2();
    if st.resumable() {
        let resume = store.clone();
        actions = actions.child(
            button("stopped-resume", "Resume", ButtonKind::Primary, ControlSize::Compact)
                .disabled(busy)
                .loading(pending)
                .on_click(move |_, _, cx| resume.update(cx, |s, cx| s.resume(cx))),
        );
    }
    actions = actions.child(
        button("stopped-new-session", "New session", ButtonKind::Secondary, ControlSize::Compact).disabled(busy).on_click(on_new_session),
    );
    if st.closable() {
        let close = store.clone();
        actions = actions.child(
            button("stopped-close", "Close", ButtonKind::Secondary, ControlSize::Compact)
                .disabled(busy)
                .on_click(move |_, _, cx| close.update(cx, |s, cx| s.close_session(cx))),
        );
    }
    let mut banner = Banner::new(BannerTone::Info, message).trailing(actions);
    if !notice.title.is_empty() {
        banner = banner.title(notice.title.clone());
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
