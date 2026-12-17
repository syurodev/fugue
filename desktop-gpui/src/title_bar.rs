//! Custom title bar: sidebar toggle and breadcrumb at left, layout and window controls at right.
//! Mirrors `desktop/src/renderer/frame/TitleBar.tsx`.

use gpui::prelude::*;
use gpui::{div, px, Context, IntoElement};
use gpui_component::{h_flex, TitleBar};
use gpui_kit_assets::IconName as Lucide;

use crate::sample_data::WINDOW_TITLE;
use crate::theme::Tokens;
use crate::widgets::{icon_button, no_click, ICON_SM};
use crate::AppFrame;

/// `h-9` in the Electron title bar; the Kit default is 34px.
const TITLE_BAR_HEIGHT: f32 = 36.0;

impl AppFrame {
    pub fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, muted) = (t.app_bg, t.fg_muted);

        let toggle_label = if self.sidebar_open { "Hide sidebar" } else { "Show sidebar" };
        let toggle = icon_button(
            "sidebar-toggle",
            Lucide::PanelLeft,
            toggle_label,
            ICON_SM,
            24.0,
            cx,
            cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)),
        );
        let left = h_flex()
            .gap_1()
            .items_center()
            .child(div().w(px(36.0)).flex().justify_center().child(toggle))
            .child(div().text_size(px(12.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(muted).child(WINDOW_TITLE));

        let right = h_flex()
            .gap(px(2.0))
            .items_center()
            .child(icon_button("layout", Lucide::LayoutGrid, "Arrange layout", ICON_SM, 24.0, cx, no_click))
            .child(icon_button("new-window", Lucide::AppWindow, "New window", ICON_SM, 24.0, cx, no_click))
            .child(div().mx(px(2.0)).w(px(1.0)).h(px(ICON_SM)).bg(Tokens::of(cx).border_subtle));

        TitleBar::new().h(px(TITLE_BAR_HEIGHT)).pl(px(4.0)).bg(app_bg).child(left).child(right)
    }
}
