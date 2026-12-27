//! What stands above the message field (FUG-578): the host's reasons and failures, the prompt the vendor holds and the
//! prompts the host holds. Each line folds in when it appears and out when it goes.

use gpui::prelude::*;
use gpui::{div, App, Context, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ComposerState, ComposerTarget};
use ui_kit::{button, fold, icon_button, lucide, px, ButtonKind, ControlSize, Tokens, COMPOSER_GAP, ICON_SM, RADIUS_MD, TEXT_SM};

use crate::composer::Composer;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrayKey {
    Error,
    ReadFailed,
    FileNotice,
    FilePending,
    Reason,
    SendHint,
    EffortReset,
    Queued,
    QueueNotice,
    QueueHead,
    Prompt(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Muted,
    Warning,
    Danger,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    DismissError,
    DismissFiles,
    CancelQueued,
    DismissNotice,
    CancelAll,
    CancelPrompt(String),
}

#[derive(Clone, Debug)]
pub(crate) struct TrayRow {
    icon: Option<Lucide>,
    text: String,
    tone: Tone,
    action: Option<Action>,
    /// A held prompt: drawn as its own small surface, in the box's fill.
    framed: bool,
}

fn row(icon: Lucide, text: impl Into<String>, tone: Tone) -> TrayRow {
    TrayRow { icon: Some(icon), text: text.into(), tone, action: None, framed: false }
}

/// The lines the composer has to say now, top to bottom.
pub(crate) fn tray_rows(st: &ComposerState, typed: Option<&str>) -> Vec<(TrayKey, TrayRow)> {
    let mut out = Vec::new();
    let queue = st.queue();
    if let Some(text) = st.queue_notice() {
        // With prompts held the only cancel is of prompts; the notice leaves when the user queues or cancels.
        let action = queue.is_empty().then_some(Action::DismissNotice);
        out.push((TrayKey::QueueNotice, TrayRow { action, ..row(Lucide::Info, text, Tone::Muted) }));
    }
    if !queue.is_empty() {
        let max = st.host().map_or(0, |h| h.queue_max);
        let head = format!("Queued {} of {max}, sent when the turn ends", queue.len());
        out.push((TrayKey::QueueHead, TrayRow { icon: None, action: Some(Action::CancelAll), ..row(Lucide::Clock, head, Tone::Muted) }));
    }
    for prompt in queue {
        let held = TrayRow {
            action: Some(Action::CancelPrompt(prompt.id.clone())),
            framed: true,
            ..row(Lucide::Clock, prompt.preview.clone(), Tone::Muted)
        };
        out.push((TrayKey::Prompt(prompt.id.clone()), held));
    }
    if st.queued() {
        let held =
            TrayRow { action: Some(Action::CancelQueued), ..row(Lucide::Clock, "Waiting for Claude to take your message", Tone::Muted) };
        out.push((TrayKey::Queued, held));
    }
    if let Some(line) = st.failure_line(typed) {
        let failed = TrayRow { action: Some(Action::DismissError), ..row(Lucide::TriangleAlert, line.to_owned(), Tone::Danger) };
        out.push((TrayKey::Error, failed));
    } else if st.read_failed() && st.host().is_none() && matches!(st.target(), ComposerTarget::Session(_)) {
        out.push((TrayKey::ReadFailed, row(Lucide::TriangleAlert, "Could not read this session's composer. It will retry.", Tone::Muted)));
    }
    if let Some(text) = st.tray().and_then(|tray| tray.notice()) {
        let said = TrayRow { action: Some(Action::DismissFiles), ..row(Lucide::TriangleAlert, text, Tone::Warning) };
        out.push((TrayKey::FileNotice, said));
    }
    if let Some(why) = st.files_block() {
        // Why Enter sends nothing yet: a file is pending, or the host refuses one.
        out.push((TrayKey::FilePending, row(Lucide::Paperclip, why, Tone::Muted)));
    }
    if let Some(text) = st.locked_text().filter(|text| !text.is_empty()).or_else(|| st.blocked_reason()) {
        // The host's own sentence for why Enter sends nothing.
        out.push((TrayKey::Reason, row(Lucide::Info, text, Tone::Muted)));
    }
    if let Some(draft) = st.draft() {
        if draft.send_blocked && !draft.send_hint.is_empty() {
            out.push((TrayKey::SendHint, row(Lucide::TriangleAlert, draft.send_hint.clone(), Tone::Warning)));
        }
        if !draft.effort_reset_note.is_empty() {
            out.push((TrayKey::EffortReset, row(Lucide::Info, draft.effort_reset_note.clone(), Tone::Muted)));
        }
    } else if let Some(host) = st.host().filter(|h| !h.effort_reset_note.is_empty()) {
        out.push((TrayKey::EffortReset, row(Lucide::Info, host.effort_reset_note.clone(), Tone::Muted)));
    }
    out
}

impl Composer {
    fn tray_line(&self, at: usize, data: &TrayRow, busy: bool, live: bool, present: bool, cx: &mut Context<Self>) -> gpui::Div {
        let t = Tokens::of(cx);
        let (muted, warning, danger, surface) = (t.fg_muted, t.status_warning, t.status_danger, t.composer_fill);
        let color = match data.tone {
            Tone::Muted => muted,
            Tone::Warning => warning,
            Tone::Danger => danger,
        };
        let store = self.store.clone();
        let action = data.action.clone().map(|action| {
            let id = ("composer-tray-action", at);
            let act = {
                let action = action.clone();
                move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                    store.update(cx, |s, cx| match &action {
                        Action::DismissError => s.dismiss_error(cx),
                        Action::DismissFiles => s.dismiss_files_notice(cx),
                        Action::CancelQueued => s.cancel_queued(cx),
                        Action::DismissNotice | Action::CancelAll => s.cancel_all_prompts(cx),
                        Action::CancelPrompt(id) => s.cancel_prompt(id, cx),
                    });
                }
            };
            // A row folding away is gone: its button must not act on what replaced it.
            let off = !present || (busy && live && !matches!(action, Action::DismissError | Action::DismissFiles));
            match action {
                Action::CancelQueued => button(id, "Cancel queued", ButtonKind::Ghost, ControlSize::Compact).on_click(act),
                Action::CancelAll => button(id, "Cancel all", ButtonKind::Ghost, ControlSize::Compact).on_click(act),
                Action::DismissError | Action::DismissFiles | Action::DismissNotice => {
                    icon_button(id, ButtonKind::Ghost, Lucide::X, "Dismiss", ControlSize::Compact, cx, act)
                }
                Action::CancelPrompt(_) => {
                    icon_button(id, ButtonKind::Ghost, Lucide::X, "Cancel this message", ControlSize::Compact, cx, act)
                }
            }
            .disabled(off)
        });
        let text = div().flex_1().min_w_0().child(data.text.clone());
        let line = h_flex()
            .w_full()
            .min_h(px(ControlSize::Compact.height()))
            .gap_2()
            .items_center()
            .px(px(ControlSize::Default.padding_x()))
            .text_size(px(TEXT_SM))
            .text_color(color)
            .children(data.icon.map(|icon| div().flex_shrink_0().child(lucide(icon, ICON_SM, cx))))
            .child(if data.framed { text.truncate() } else { text })
            .children(action);
        let line = if data.framed { line.rounded(px(RADIUS_MD)).bg(surface).pr_1() } else { line };
        // The gap is inside the row, so it folds away with it.
        div().w_full().pb(px(COMPOSER_GAP * 0.5)).child(line)
    }

    /// The tray, or nothing while it has no line, on screen or folding away.
    pub(crate) fn tray(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let store = self.store.read(cx);
        let (live, rows) = (store.is_live(), tray_rows(store.state(), store.state().key().and_then(|key| store.typed_text(&key))));
        let busy = store.state().busy();
        if !self.retired {
            self.held.update(rows);
        }
        let shown: Vec<_> =
            self.held.sample(window, cx).into_iter().map(|(held, u)| (held.value.clone(), u, held.natural.clone(), held.present)).collect();
        if shown.is_empty() {
            return None;
        }
        let lines: Vec<_> = shown
            .into_iter()
            .enumerate()
            .map(|(at, (data, u, natural, present))| {
                let line = self.tray_line(at, &data, busy, live, present, cx);
                fold(line, u, &natural, cx)
            })
            .collect();
        Some(v_flex().w_full().children(lines))
    }
}
