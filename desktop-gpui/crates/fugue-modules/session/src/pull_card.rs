//! The card of a sidebar row (FUG-685): the session's title, the pull requests it created and where it runs. It opens
//! beside the sidebar, so it covers no row, under the pointer after a short delay or from the keyboard with Space, and
//! it fades and slides both ways. Under reduced motion it only fades. There is none while the team's card is up.
//!
//! Escape closes it however it opened. Opened by the pointer it takes no keyboard, so what was being typed into goes
//! on taking it. While the card has the keyboard (Space, or a press inside it): up and down move between the pull
//! requests, Enter and Space open one, left closes; closing gives the keyboard back to where it was.

use std::time::Duration;

use fugue_store::{PullRequest, RowKind, SessionStore, TreeRow, WindowKey};
use gpui::prelude::*;
use gpui::{
    accesskit::Role, anchored, deferred, div, point, App, Bounds, Context, Empty, Entity, FocusHandle, KeyDownEvent, Pixels, ScrollHandle,
    SharedString, Subscription, Task, Window,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::v_flex;
use ui_kit::{
    ease_in_out, panel_row, panel_shadow, px, scrollbar_for, Morph, Opening, Tokens, PANEL_PAD, RADIUS_PANEL, TEXT_BODY, TEXT_CAPTION,
};

use crate::links::open_public;
use crate::pull_face;
use crate::pull_intent::{Intent, Step};
use crate::pull_shown::{middle_cut, Shown};
use crate::team_card::TeamCard;
use crate::tree_row::place_line;

/// The pointer rests this long on a row before its card opens: long enough that moving down the list opens nothing.
const OPEN_DELAY: Duration = Duration::from_millis(400);
/// Time to cross from a row to its card, and back.
const CLOSE_DELAY: Duration = Duration::from_millis(200);

const WIDTH: f32 = 300.0;
const MAX_LIST_H: f32 = 320.0;
const ENTRY_H: f32 = 46.0;
/// From the row's right edge past the sidebar's padding.
const GAP: f32 = 16.0;
const EDGE: f32 = 8.0;
/// The characters of the branch and folder line that fit the card on one line.
const PLACE_CHARS: usize = 40;
/// Room inside the scrolling list for a focus ring.
const RING: f32 = 3.0;
/// How far the card slides out from the sidebar as it appears.
const SLIDE: f32 = 8.0;

/// The session a row is of, as the tree holds it.
fn session_of(store: &SessionStore, id: &str) -> Option<TreeRow> {
    store.tree().rows().iter().find_map(|row| match &row.kind {
        RowKind::Lead { session, .. } | RowKind::Member(session) | RowKind::Session(session) | RowKind::Closed(session) => {
            (session.session_id == id).then(|| session.clone())
        }
        _ => None,
    })
}

pub(crate) struct PullCard {
    store: Entity<SessionStore>,
    /// The window the card is in: what the store holds for it is its own.
    key: WindowKey,
    /// The tree takes the keyboard back when there is nowhere it came from.
    tree_focus: FocusHandle,
    /// Where the keyboard was when the card opened.
    before: Option<FocusHandle>,
    team: Entity<TeamCard>,
    /// Takes Escape while the card is open.
    escape: Option<Subscription>,
    /// What the card says about pull requests.
    said: Shown,
    intent: Intent,
    /// The session shown and where its row is; kept while the card closes.
    shown: Option<(TreeRow, Bounds<Pixels>)>,
    open: bool,
    morph: Morph,
    /// The row the wait to open is for.
    waiting: Option<Bounds<Pixels>>,
    timer: Option<Task<()>>,
    focus: FocusHandle,
    entries: Vec<FocusHandle>,
    scroll: ScrollHandle,
    /// The keyboard is to go to the card at the next render.
    focus_next: bool,
}

impl PullCard {
    pub(crate) fn new(
        store: Entity<SessionStore>,
        key: WindowKey,
        team: Entity<TeamCard>,
        tree_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&store, window, |this, store, window, cx| {
            let Some((row, _)) = &mut this.shown else { return };
            // A row the tree no longer holds takes its card down at once.
            match session_of(store.read(cx), &row.session_id) {
                Some(now) => *row = now,
                None => this.shut(window, cx),
            }
            cx.notify();
        })
        .detach();
        let vault = store.read(cx).vault().clone();
        cx.observe_in(&vault, window, |this, _, window, cx| {
            let store = this.store.read(cx);
            if this.shown.is_some() && store.is_live() && store.vault_blocks(cx) {
                this.shut(window, cx);
            }
        })
        .detach();
        let focus = cx.focus_handle();
        // The keyboard going elsewhere leaves no card floating behind it.
        cx.on_focus_out(&focus, window, |this, _, window, cx| this.close(window, cx)).detach();
        Self {
            store,
            key,
            tree_focus,
            before: None,
            team,
            escape: None,
            said: Shown::default(),
            intent: Intent::default(),
            shown: None,
            open: false,
            morph: Morph::lasting(Opening::SURFACE),
            waiting: None,
            timer: None,
            focus,
            entries: Vec::new(),
            scroll: ScrollHandle::new(),
            focus_next: false,
        }
    }

    /// The pointer entered or left the row of `session`, which is at `at`.
    pub(crate) fn hover_row(&mut self, session: &str, over: bool, at: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let step = if over { self.intent.enter_row(session) } else { self.intent.leave_row(session) };
        if over {
            self.waiting = at;
        }
        self.take(step, window, cx);
    }

    fn take(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let (delay, show) = match step {
            Step::Keep => return,
            Step::Stop => {
                self.timer = None;
                return;
            }
            Step::Show(session) => (OPEN_DELAY, Some(session)),
            // A key press makes gpui report the resting pointer gone. A card that holds the keyboard, or is
            // about to, stays up then.
            Step::Hide if window.last_input_was_keyboard() && (self.focus_next || self.focus.contains_focused(window, cx)) => {
                self.timer = None;
                return;
            }
            Step::Hide => (CLOSE_DELAY, None),
        };
        self.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update_in(cx, |this, window, cx| match show {
                Some(session) => {
                    let at = this.waiting;
                    this.show(&session, at, window, cx);
                }
                None => this.close(window, cx),
            })
            .ok();
        }));
    }

    fn show(&mut self, session: &str, at: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if store.is_live() && store.vault_blocks(cx) || self.team.read(cx).is_open() {
            return;
        }
        let (Some(at), Some(row)) = (at, session_of(store, session)) else { return };
        if !self.focus.contains_focused(window, cx) {
            self.before = window.focused(cx);
        }
        self.said = Shown::default();
        let (card, here) = (cx.weak_entity(), window.window_handle());
        self.escape = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() || window.window_handle() != here {
                return;
            }
            if card.update(cx, |card, cx| card.close(window, cx)).is_ok() {
                cx.stop_propagation();
            }
        }));
        self.shown = Some((row, at));
        self.open = true;
        self.intent.opened(session);
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        let key = self.key;
        self.store.update(cx, |store, cx| store.open_pulls(key, session, cx));
        cx.notify();
    }

    /// Space on a row of the tree: the card opens with the keyboard in it.
    pub(crate) fn open_by_key(&mut self, session: &str, at: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        self.timer = None;
        self.show(session, at, window, cx);
        self.focus_next = self.open;
    }

    /// Closes with the animation. A keyboard that was in the card goes back to where it was.
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.timer = None;
        self.intent.closed();
        if !std::mem::take(&mut self.open) {
            return;
        }
        self.focus_next = false;
        self.escape = None;
        let before = self.before.take();
        if self.focus.contains_focused(window, cx) {
            window.focus(before.as_ref().unwrap_or(&self.tree_focus), cx);
        }
        let key = self.key;
        self.store.update(cx, |store, _| store.close_pulls(key));
        cx.notify();
    }

    /// Takes the card down at once: its row, or the whole sidebar, is going.
    pub(crate) fn shut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        self.dismiss(cx);
    }

    /// As `shut`, where there is no window to move the keyboard in: for a sidebar being hidden.
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        self.intent.closed();
        if std::mem::take(&mut self.open) {
            let key = self.key;
            self.store.update(cx, |store, _| store.close_pulls(key));
        }
        self.escape = None;
        self.before = None;
        self.shown = None;
        self.morph = Morph::lasting(Opening::SURFACE);
        cx.notify();
    }

    /// The session whose open card hangs on a row, and where the card thinks the row is.
    pub(crate) fn tracked(&self) -> Option<(&str, Bounds<Pixels>)> {
        self.shown.as_ref().filter(|_| self.open).map(|(row, at)| (row.session_id.as_str(), *at))
    }

    /// Where the row is now; one that has scrolled out of the list takes the card down.
    pub(crate) fn place(&mut self, at: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        match (at, &mut self.shown) {
            (Some(at), Some((_, was))) => *was = at,
            _ => self.shut(window, cx),
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let at = self.entries.iter().position(|handle| handle.is_focused(window));
        let last = self.entries.len().checked_sub(1);
        let next = match (event.keystroke.key.as_str(), at, last) {
            ("left", _, _) => return self.close(window, cx),
            ("space", None, _) => return self.close(window, cx),
            ("down", Some(ix), Some(last)) => (ix + 1).min(last),
            ("up", Some(ix), _) => ix.saturating_sub(1),
            ("down", None, Some(_)) => 0,
            ("up", None, Some(last)) => last,
            _ => return,
        };
        cx.stop_propagation();
        window.focus(&self.entries[next], cx);
        self.scroll.scroll_to_item(next);
        cx.notify();
    }

    fn entry(&self, ix: usize, pull: &PullRequest, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.entries.get(ix).is_some_and(|handle| handle.is_focused(window));
        // None on a card that is on its way out, though it is still seen.
        let url = pull.url().filter(|_| self.open);
        let row = panel_row(("pull", ix), pull_face::spoken(pull), ENTRY_H, focused, url.is_some(), pull_face::entry(pull, cx), cx);
        row.when_some(self.entries.get(ix), |el, handle| el.track_focus(handle)).on_click(cx.listener(move |this, _, window, cx| {
            // The row may have been drawn before the card was closed.
            if let Some(url) = url.as_ref().filter(|_| this.open) {
                open_public(url, cx);
                this.close(window, cx);
            }
        }))
    }

    /// The entries: as they are while they fit, so a focus ring is whole, else in a box that scrolls.
    fn listed(&self, entries: Vec<gpui::AnyElement>, window: &Window) -> gpui::AnyElement {
        let max_h = px(MAX_LIST_H).min(window.viewport_size().height * 0.6);
        if px(ENTRY_H) * entries.len() as f32 <= max_h {
            return v_flex().w_full().children(entries).into_any_element();
        }
        let area = v_flex().id("pull-list").w_full().max_h(max_h).p(px(RING)).overflow_y_scroll().track_scroll(&self.scroll);
        scrollbar_for(area.children(entries), &self.scroll).into_any_element()
    }

    /// What the card says under the title: the entries, or why there are none.
    fn body(&mut self, row: &TreeRow, window: &mut Window, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        self.said.follow(self.open, &row.session_id, self.store.read(cx).pulls().current(self.key));
        let (answer, failed) = (self.said.answer.clone(), self.said.failed);
        let quiet = |text: String, cx: &App| {
            let muted = Tokens::of(cx).fg_muted;
            div().px_2().text_size(px(TEXT_CAPTION)).text_color(muted).child(text).into_any_element()
        };
        let mut out = Vec::new();
        let pulls = answer.as_ref().map(|answer| answer.pulls.as_slice()).unwrap_or_default();
        self.entries.resize_with(pulls.len(), || cx.focus_handle().tab_stop(true));
        match &answer {
            Some(answer) if answer.vault_locked => out.push(quiet("Unlock the vault to see pull requests.".into(), cx)),
            Some(answer) if !answer.pulls.is_empty() || answer.hidden > 0 => {
                let entries: Vec<_> =
                    answer.pulls.iter().enumerate().map(|(ix, pull)| self.entry(ix, pull, window, cx).into_any_element()).collect();
                if !entries.is_empty() {
                    out.push(self.listed(entries, window));
                }
                if answer.hidden > 0 {
                    out.push(quiet(pull_face::hidden(answer.hidden), cx));
                }
                if !answer.reader_hint.is_empty() {
                    out.push(quiet(answer.reader_hint.clone(), cx));
                }
            }
            // Only a row that counts pull requests has something to wait for.
            None if row.pull_count > 0 && failed => out.push(quiet("Couldn't read the pull requests.".into(), cx)),
            None if row.pull_count > 0 => out.push(quiet("Loading pull requests\u{2026}".into(), cx)),
            _ => {}
        }
        out
    }
}

impl Render for PullCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let u = self.morph.progress(self.open, window, cx);
        if u <= 0.0 && !self.open {
            self.shown = None;
        }
        let Some((row, at)) = self.shown.clone() else { return Empty.into_any_element() };
        let body = self.body(&row, window, cx);
        if std::mem::take(&mut self.focus_next) {
            let first = self.entries.first().unwrap_or(&self.focus).clone();
            window.focus(&first, cx);
        }
        let t = Tokens::of(cx);
        let shown = ease_in_out(u);
        let slide = if cx.reduce_motion() { 0.0 } else { SLIDE * (1.0 - shown) };
        let left = at.right() + px(GAP - slide);
        let width = px(WIDTH).min(window.viewport_size().width - at.right() - px(GAP + EDGE));
        // Whole: the row cuts it, and the store bounds its length.
        let title = div().px_2().py_1().text_size(px(TEXT_BODY)).child(row.title.clone());
        let place = place_line(&row).map(|place| {
            let full = SharedString::from(place.clone());
            div()
                .id("pull-place")
                .role(Role::Label)
                .aria_label(full.clone())
                .px_2()
                .py_1()
                .truncate()
                .text_size(px(TEXT_CAPTION))
                .text_color(t.fg_muted)
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                .child(middle_cut(&place, PLACE_CHARS))
        });
        let card = v_flex()
            .id("pull-card")
            .w(width)
            .p(px(PANEL_PAD))
            .gap_1()
            .rounded(px(RADIUS_PANEL))
            .bg(t.panel_fill)
            .shadow(vec![panel_shadow(shown, cx)])
            .opacity(shown)
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.on_key(event, window, cx)))
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                let step = if *over { this.intent.enter_card() } else { this.intent.leave_card() };
                this.take(step, window, cx);
            }))
            .child(title)
            .children(body)
            .children(place);
        let placed = anchored().position(point(left, at.top())).snap_to_window_with_margin(px(EDGE)).child(card);
        deferred(placed).with_priority(1).into_any_element()
    }
}
