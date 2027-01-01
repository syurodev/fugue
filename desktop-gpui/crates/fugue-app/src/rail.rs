//! Narrow left icon rail. Mirrors `desktop/src/renderer/frame/LeftRail.tsx`.

use gpui::prelude::*;
use gpui::{div, App, ClickEvent, Context, IntoElement, SharedString, Window};
use gpui_component::button::Button;
use gpui_component::{v_flex, Disableable as _, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{icon_button, presence, sliding_wash, ButtonKind, ControlSize, Tokens, RADIUS_CONTROL};

use fugue_store::SlotKind;

use crate::frame::AppFrame;
use crate::modules::{command, has_view, press, Press};
use ui_kit::{px, screen_px};

/// As wide as its button: the frame's gap on both sides is all the room the rail needs.
pub const RAIL_WIDTH: f32 = 28.0;
/// The rail's buttons are as wide as the rail, and its icons larger than a compact control's: the app's main navigation.
pub(crate) const RAIL_BUTTON: f32 = RAIL_WIDTH;
const RAIL_ICON: f32 = 20.0;

/// One button of the rail, a module's or Settings'.
fn rail_button(
    id: &'static str,
    icon: Lucide,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let button = icon_button(id, ButtonKind::Ghost, icon, label, ControlSize::Compact, cx, on_click);
    button.size(px(RAIL_BUTTON)).icon(Icon::new(icon).with_size(Size::Size(px(RAIL_ICON))))
}

/// Rail items in the Electron order; the string is the tooltip and the flag marks the one that carries the pending dot.
const ITEMS: [(&str, Lucide, &str, bool); 11] = [
    ("rail-sessions", Lucide::MessageSquare, "Workspaces & Sessions", false),
    ("rail-code", Lucide::FileCode, "Code", false),
    ("rail-tasks", Lucide::ListTodo, "Tasks", false),
    ("rail-inbox", Lucide::Inbox, "Inbox & Approvals", true),
    ("rail-teams", Lucide::Users, "Teams", false),
    ("rail-accounts", Lucide::CircleUser, "Accounts & Quota", false),
    ("rail-vault", Lucide::KeyRound, "Vault & Secrets", false),
    ("rail-ssh", Lucide::Server, "SSH configurations", false),
    ("rail-database", Lucide::Database, "Database", false),
    ("rail-api", Lucide::Globe, "API client", false),
    ("rail-argocd", Lucide::Ship, "ArgoCD", false),
];

/// The module of each rail item; one with no view yet is not drawn (`modules::has_view`). A module opens in the active
/// slot, and the rail marks the kind the active slot shows.
/// Naming trap: the "Tasks" item is the task hub (`Workitems`), the "Teams" item is `Tasks`.
fn target(id: &str) -> Option<SlotKind> {
    match id {
        "rail-sessions" => Some(SlotKind::Session),
        "rail-code" => Some(SlotKind::Code),
        "rail-tasks" => Some(SlotKind::Workitems),
        "rail-inbox" => Some(SlotKind::Inbox),
        "rail-teams" => Some(SlotKind::Tasks),
        "rail-accounts" => Some(SlotKind::Accounts),
        "rail-vault" => Some(SlotKind::Vault),
        "rail-ssh" => Some(SlotKind::Ssh),
        "rail-database" => Some(SlotKind::Database),
        "rail-api" => Some(SlotKind::Api),
        "rail-argocd" => Some(SlotKind::ArgoCd),
        _ => None,
    }
}

/// Where the item of `kind` stands in the rail, counted from the top; none for a kind with no item.
pub(crate) fn rail_place(kind: SlotKind) -> Option<usize> {
    ITEMS.into_iter().filter_map(|item| target(item.0).filter(|m| has_view(*m))).position(|module| module == kind)
}

impl AppFrame {
    /// A rail item (`modules::press` says what happens).
    pub(crate) fn rail_pressed(&mut self, kind: SlotKind, cx: &mut Context<Self>) {
        self.take_press(kind, press(kind, self.section, self.sidebar_open, self.grid.active_kind()), cx);
    }

    /// The palette command that stands for a rail item.
    pub(crate) fn rail_command(&mut self, kind: SlotKind, cx: &mut Context<Self>) {
        self.take_press(kind, command(kind, self.section, self.sidebar_open, self.grid.active_kind()), cx);
    }

    fn take_press(&mut self, kind: SlotKind, next: Press, cx: &mut Context<Self>) {
        if self.gated(cx) || !has_view(kind) {
            return;
        }
        if next.section.has_view() {
            self.set_section(next.section, cx);
        }
        if next.sidebar_open != self.sidebar_open {
            self.toggle_sidebar(cx);
        }
        if next.open_slot {
            self.open_kind(kind, cx);
        }
        // The sidebar may show another section now.
        self.sync_modules(cx);
        cx.notify();
    }

    pub fn render_rail(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, warning, selected) = (t.app_bg, t.status_warning, t.selected_wash);
        let current = self.grid.active_kind();
        let pending = self.store.read(cx).approvals().read(cx).pending_count();

        // An item with no module is left out until it has one (FUG-573).
        let modules = ITEMS.into_iter().filter_map(|item| target(item.0).filter(|m| has_view(*m)).map(|module| (item, module)));
        // The wash of the slot's module slides between the items.
        let side = px(RAIL_BUTTON);
        let pitch = side + screen_px(f32::from(window.rem_size()) / 4.0);
        let wash = rail_place(current).map(|place| pitch * place as f32);
        let wash = sliding_wash("rail-wash", wash, self.wash_slides.take(), (side, px(RADIUS_CONTROL)), selected);
        let top = v_flex().relative().items_center().gap_1().child(wash).children(modules.map(|((id, icon, label, counts), module)| {
            // The Inbox's dot and its tooltip count are the host's real pending count.
            let label: SharedString =
                if id == "rail-inbox" && pending > 0 { format!("{label} ({pending} pending)").into() } else { label.into() };
            let button = rail_button(
                id,
                icon,
                label,
                cx,
                cx.listener(move |this, _, window, cx| this.travel_press(window, cx, |this, cx| this.rail_pressed(module, cx))),
            );
            div().relative().rounded(px(RADIUS_CONTROL)).debug_selector(move || id.into()).child(button).when(counts, |el| {
                // `ring-2 ring-app-bg` in Electron: a 6px dot with a 2px app-bg halo.
                let mark = div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .size(px(10.0))
                    .rounded_full()
                    .bg(app_bg)
                    .child(div().m(px(2.0)).size(px(6.0)).rounded_full().bg(warning));
                el.child(presence("rail-pending-dot", pending > 0, mark))
            })
        }));

        // Settings opens only on a live host with the vault unlocked; the window refuses otherwise, and the button
        // says so by being off in the demo.
        let live = self.store.read(cx).is_live();
        let settings = rail_button(
            "rail-settings",
            Lucide::Settings,
            "Settings",
            cx,
            cx.listener(|_, _, _, cx| crate::settings_window::open_settings(cx)),
        )
        .disabled(!live);
        let rail = v_flex().w(px(RAIL_WIDTH)).flex_shrink_0().h_full().py_1().items_center().justify_between();
        self.reveal.content(rail.child(top).child(settings))
    }
}
