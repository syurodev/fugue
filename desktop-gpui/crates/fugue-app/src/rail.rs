//! Narrow left icon rail. Mirrors `desktop/src/renderer/frame/LeftRail.tsx`.

use gpui::prelude::*;
use gpui::{div, px, Context, IntoElement, SharedString};
use gpui_component::{v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{icon_button, no_click, ButtonKind, ControlSize, Tokens, RADIUS_CONTROL};

use fugue_store::SlotKind;

use crate::frame::AppFrame;

/// Wide enough for a compact icon button with a few pixels either side.
pub const RAIL_WIDTH: f32 = 40.0;

/// Rail items in the Electron order; the string is the tooltip and the flag marks the one that carries the pending dot.
const ITEMS: [(&str, Lucide, &str, bool); 10] = [
    ("rail-sessions", Lucide::MessageSquare, "Workspaces & Sessions", false),
    ("rail-files", Lucide::FolderTree, "Files", false),
    ("rail-tasks", Lucide::ListTodo, "Tasks", false),
    ("rail-inbox", Lucide::Inbox, "Inbox & Approvals", true),
    ("rail-teams", Lucide::Users, "Teams", false),
    ("rail-accounts", Lucide::CircleUser, "Accounts & Quota", false),
    ("rail-vault", Lucide::KeyRound, "Vault & Secrets", false),
    ("rail-ssh", Lucide::Server, "SSH configurations", false),
    ("rail-database", Lucide::Database, "Database", false),
    ("rail-api", Lucide::Globe, "API client", false),
];

/// The rail items that open a module today; the others do nothing yet. A module opens in the active slot, and the
/// rail marks the kind the active slot shows.
fn target(id: &str) -> Option<SlotKind> {
    match id {
        "rail-sessions" => Some(SlotKind::Session),
        "rail-accounts" => Some(SlotKind::Accounts),
        "rail-vault" => Some(SlotKind::Vault),
        "rail-inbox" => Some(SlotKind::Inbox),
        _ => None,
    }
}

impl AppFrame {
    pub fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, warning, selected) = (t.app_bg, t.status_warning, t.selected_wash);
        let current = self.grid.active_kind();
        let pending = self.store.read(cx).approvals().read(cx).pending_count();

        let top = v_flex().items_center().gap_1().children(ITEMS.into_iter().map(|(id, icon, label, dot)| {
            let module = target(id);
            // The Inbox's dot and its tooltip count are the host's real pending count.
            let dot = dot && pending > 0;
            let label: SharedString =
                if id == "rail-inbox" && pending > 0 { format!("{label} ({pending} pending)").into() } else { label.into() };
            let button = match module {
                Some(module) => icon_button(
                    id,
                    ButtonKind::Ghost,
                    icon,
                    label,
                    ControlSize::Compact,
                    cx,
                    cx.listener(move |this, _, _, cx| this.open_kind(module, cx)),
                ),
                None => icon_button(id, ButtonKind::Ghost, icon, label, ControlSize::Compact, cx, no_click).disabled(true),
            };
            div().relative().rounded(px(RADIUS_CONTROL)).when(module == Some(current), |el| el.bg(selected)).child(button).when(dot, |el| {
                // `ring-2 ring-app-bg` in Electron: a 6px dot with a 2px app-bg halo.
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .size(px(10.0))
                        .rounded_full()
                        .bg(app_bg)
                        .child(div().m(px(2.0)).size(px(6.0)).rounded_full().bg(warning)),
                )
            })
        }));

        // Settings opens only on a live host with the vault unlocked; the window refuses otherwise, and the button
        // says so by being off in the demo.
        let live = self.store.read(cx).is_live();
        let settings = icon_button(
            "rail-settings",
            ButtonKind::Ghost,
            Lucide::Settings,
            "Settings",
            ControlSize::Compact,
            cx,
            cx.listener(|_, _, _, cx| crate::settings_window::open_settings(cx)),
        )
        .disabled(!live);
        v_flex().w(px(RAIL_WIDTH)).flex_shrink_0().h_full().py_1().items_center().justify_between().child(top).child(settings)
    }
}
