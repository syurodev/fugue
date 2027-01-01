//! Custom title bar: sidebar toggle and breadcrumb at left, layout and window controls at right.
//! Mirrors `desktop/src/renderer/frame/TitleBar.tsx`.

use fugue_store::Preset;
use gpui::prelude::*;
use gpui::{div, Context, IntoElement};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::{h_flex, Disableable as _, TitleBar};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{icon_button, no_click, ButtonKind, ControlSize, Tokens, ICON_SM};

use crate::frame::AppFrame;
use crate::rail::{RAIL_BUTTON, RAIL_WIDTH};
use ui_kit::px;

/// `h-9` in the Electron title bar; the Kit default is 34px.
const TITLE_BAR_HEIGHT: f32 = 36.0;

impl AppFrame {
    pub fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, muted) = (t.app_bg, t.fg_muted);

        let gated = self.gated(cx);
        let toggle_label = if self.sidebar_open { "Hide sidebar" } else { "Show sidebar" };
        let toggle = icon_button(
            "sidebar-toggle",
            ButtonKind::Ghost,
            Lucide::PanelLeft,
            toggle_label,
            ControlSize::Compact,
            cx,
            cx.listener(|this, _, window, cx| this.travel_press(window, cx, |this, cx| this.toggle_sidebar(cx))),
        )
        // It stands in the rail's column, which is narrower than a compact button.
        .size(px(RAIL_BUTTON));
        let left = h_flex()
            .gap_1()
            .items_center()
            .when(!gated, |el| {
                el.child(div().w(px(RAIL_WIDTH)).flex().justify_center().debug_selector(|| "sidebar-toggle".into()).child(toggle))
            })
            .child(div().text_size(px(12.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(muted).child(self.breadcrumb(cx)));

        let right = h_flex()
            .gap(px(2.0))
            .items_center()
            .child(self.arrange_layout(cx))
            .child(self.new_window_button(cx))
            .when(!cfg!(target_os = "macos"), |el| el.child(div().mx(px(2.0)).w(px(1.0)).h(px(ICON_SM)).bg(Tokens::of(cx).border_subtle)));

        TitleBar::new()
            .h(px(TITLE_BAR_HEIGHT))
            .when(!cfg!(target_os = "macos"), |el| el.pl(px(4.0)))
            .bg(app_bg)
            .child(left)
            .when(!gated, |el| el.child(right))
    }

    /// The New window button: opens another main window, off while every id of the pool is in use.
    fn new_window_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let room = crate::main_windows::can_open_more(cx);
        let tip = if room { "New window".to_owned() } else { format!("All {} windows are open", fugue_store::MAX_WINDOWS) };
        icon_button("new-window", ButtonKind::Ghost, Lucide::AppWindow, tip, ControlSize::Compact, cx, |_, _, cx| {
            crate::main_windows::open_new(cx)
        })
        .disabled(!room)
    }

    /// The Arrange layout button: a menu of the presets, the current one marked.
    fn arrange_layout(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.grid.preset();
        let frame = cx.entity().downgrade();
        icon_button("layout", ButtonKind::Ghost, Lucide::LayoutGrid, "Arrange layout", ControlSize::Compact, cx, no_click)
            .disabled(self.gated(cx))
            .dropdown_menu(move |menu, _, _| {
                [(Preset::OneUp, "1-up"), (Preset::TwoUp, "2-up"), (Preset::TwoByTwo, "2\u{00d7}2")].into_iter().fold(
                    menu,
                    |menu, (preset, label)| {
                        let frame = frame.clone();
                        menu.item(PopupMenuItem::new(label).checked(current == Some(preset)).on_click(move |_, window, cx| {
                            let pointer = !window.last_input_was_keyboard();
                            frame
                                .update(cx, |this, cx| {
                                    let active = this.grid.active();
                                    this.travel(pointer, active, window, cx, |this, cx| this.apply_preset(preset, cx));
                                })
                                .ok();
                        }))
                    },
                )
            })
    }
}
