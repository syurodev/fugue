//! `AccountsView`: the pane's list of vendor cards, its banner and its empty state. It observes the store,
//! keeps only view state (the masked code field of each vendor, the last blocked link, the clock tick),
//! and calls the store for everything that changes data. The refresh button is the slot header's action.

use std::collections::HashMap;
use std::time::Duration;

use fugue_store::{AccountsEvent, AccountsStore, Clock};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription, Task, Window};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{button, icon_button, lucide, ButtonKind, ControlSize, Tokens, ICON_SM, RADIUS_CARD};
use ui_kit::{centered_scroll, px};

/// Relative times ("2m ago", "Paused · 1h35m") are worded again this often while the pane is open.
const TICK: Duration = Duration::from_secs(30);

pub struct AccountsView {
    pub(crate) store: Entity<AccountsStore>,
    /// One masked code field per vendor, made when its login first shows one.
    pub(crate) codes: HashMap<String, Entity<InputState>>,
    /// The last link the user asked to open that the URL boundary refused.
    pub(crate) url_error: Option<SharedString>,
    pub(crate) subscriptions: Vec<Subscription>,
    _tick: Task<()>,
}

impl AccountsView {
    /// True while the input method holds an uncommitted composition in a sign-in code field.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.codes.values().any(|field| field.read(cx).is_composing())
    }

    pub fn new(store: Entity<AccountsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&store, |_, _, cx| cx.notify());
        // A login that ended has no use for what was typed into its code field: empty it.
        let ended = cx.subscribe_in(&store, window, |this, _, event: &AccountsEvent, window, cx| {
            let (AccountsEvent::LoginEnded { vendor } | AccountsEvent::CodeAccepted { vendor }) = event;
            this.clear_code(vendor, window, cx);
        });
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        });
        Self { store, codes: HashMap::new(), url_error: None, subscriptions: vec![observe, ended], _tick: tick }
    }

    /// The pane was opened: the store checks the vendors if the last check is old.
    pub fn opened(&self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.opened(cx));
    }

    pub(crate) fn clear_code(&mut self, vendor: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.codes.get(vendor) {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn banner(&self, list_error: Option<&str>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = Tokens::of(cx);
        let (message, dismissible): (SharedString, bool) = match (list_error, &self.url_error) {
            (Some(error), _) => (error.to_owned().into(), false),
            (None, Some(error)) => (error.clone(), true),
            (None, None) => return None,
        };
        let tone = t.tone_danger;
        let dismiss = dismissible.then(|| {
            icon_button(
                "accounts-banner-dismiss",
                ButtonKind::Ghost,
                Lucide::X,
                "Dismiss",
                ControlSize::Compact,
                cx,
                cx.listener(|this, _, _, cx| {
                    this.url_error = None;
                    cx.notify();
                }),
            )
        });
        Some(
            h_flex()
                .gap_2()
                .items_start()
                .px_3()
                .py_2()
                .rounded(px(RADIUS_CARD))
                .bg(tone.bg)
                .text_color(tone.fg)
                .child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(tone.fg).mt(px(2.0)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).child("Accounts error"))
                        .child(div().text_size(px(12.0)).child(message)),
                )
                .children(dismiss)
                .into_any_element(),
        )
    }

    fn empty(&self, refreshing: bool, loading: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (fg, muted, soft) = (t.fg, t.fg_muted, t.fill_soft);
        if loading {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .text_color(muted)
                .child("Loading accounts…")
                .into_any_element();
        }
        let refresh = button("accounts-empty-refresh", "Refresh", ButtonKind::Primary, ControlSize::Default)
            .loading(refreshing)
            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.refresh_all(cx))));
        v_flex()
            .w_full()
            .items_center()
            .gap_3()
            .p_6()
            .child(div().size(px(36.0)).rounded_full().bg(soft).flex().items_center().justify_center().child(lucide(
                Lucide::CircleQuestionMark,
                16.0,
                cx,
            )))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(340.0))
                    .items_center()
                    .gap_1()
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Account status unknown"))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(muted)
                            .text_center()
                            .child("Refresh to read vendor login status and rate-limit windows from the host."),
                    ),
            )
            .child(refresh)
            .into_any_element()
    }
}

impl Render for AccountsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = Clock::system();
        let store = self.store.read(cx);
        let state = store.state().clone();
        let loading = store.is_loading();
        let banner = self.banner(state.list_error.as_deref(), cx);
        if !state.has_snapshot && state.order.is_empty() {
            // The error banner stays at the top; only the empty state under it is centred and scrolls.
            let empty = centered_scroll("accounts-empty", self.empty(state.refreshing, loading, cx));
            let under = div().flex_1().min_h_0().child(empty);
            return v_flex().size_full().gap_3().p_4().children(banner).child(under).into_any_element();
        }
        let list_error = state.list_error.is_some();
        let cards: Vec<AnyElement> = state
            .list()
            .map(|account| {
                let login = state.logins.get(&account.vendor);
                let checking_vendor = state.checking.contains(&account.vendor);
                self.card(account, login, &clock, state.refreshing || checking_vendor, checking_vendor, list_error, window, cx)
            })
            .collect();
        v_flex()
            .id("accounts-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(v_flex().w_full().gap_3().px_4().pt_2().pb_4().children(banner).children(cards))
            .into_any_element()
    }
}

/// The slot header's Refresh button, which checks every vendor. The frame draws it next to the slot's own
/// buttons; it reads the store directly so it stays disabled while a refresh runs.
pub fn refresh_action(store: &Entity<AccountsStore>, cx: &App) -> impl IntoElement {
    let refreshing = store.read(cx).state().refreshing;
    let store = store.clone();
    icon_button("accounts-refresh", ButtonKind::Ghost, Lucide::RefreshCw, "Refresh accounts", ControlSize::Compact, cx, move |_, _, cx| {
        store.update(cx, |s, cx| s.refresh_all(cx));
    })
    .loading(refreshing)
    .disabled(refreshing)
}
