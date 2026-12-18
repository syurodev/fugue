//! Sidebar island: header, new-session button, filter field and the grouped session list. The list itself
//! is the session module's view. Mirrors `desktop/src/renderer/frame/Sidebar.tsx` and the Kit's
//! `SidebarShell`.

use std::rc::Rc;

use fugue_kit::{button, icon_button, island, lucide, no_click, search_input, ButtonKind, ControlSize, Tokens, ICON_SM};
use fugue_module_session::{OnPick, SessionList};
use gpui::prelude::*;
use gpui::{div, px, Context, FontWeight, IntoElement};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use crate::frame::AppFrame;

pub const SIDEBAR_WIDTH: f32 = 260.0;

impl AppFrame {
    pub fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (fg, border) = (t.fg, t.border_subtle);
        let query = self.filter.read(cx).value().trim().to_lowercase();

        let header = h_flex()
            .h(px(40.0))
            .flex_shrink_0()
            .px_3()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(border)
            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Workspaces"))
            .child(icon_button("new-workspace", ButtonKind::Ghost, Lucide::Plus, "New workspace", ControlSize::Compact, cx, no_click));

        let toolbar = v_flex()
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .pt_3()
            .pb_2()
            .child(
                // The Kit centres a button's content and keeps the knob private, so the content is
                // passed as a full-width child to get the Electron start alignment.
                button("new-session", ButtonKind::Secondary, ControlSize::Default)
                    .w_full()
                    .child(h_flex().w_full().gap_2().px_1().items_center().child(lucide(Lucide::Plus, ICON_SM, cx)).child("New session"))
                    .on_click(no_click),
            )
            .child(search_input(&self.filter, ControlSize::Default, cx));

        let (store, fold_store) = (self.store.clone(), self.store.clone());
        let on_select: OnPick = Rc::new(move |id, cx| store.update(cx, |store, cx| store.select_session(id.clone(), cx)));
        let on_fold: OnPick = Rc::new(move |id, cx| fold_store.update(cx, |store, cx| store.toggle_fold(id, cx)));
        let state = self.store.read(cx);
        let list = SessionList {
            groups: state.groups(),
            selected: state.selected(),
            fold_open: state.fold_open(),
            query: &query,
            on_select,
            on_fold,
        };
        let sections = list.sections(cx);

        island(cx)
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .child(header)
            .child(toolbar)
            .child(v_flex().id("sidebar-body").flex_1().min_h_0().overflow_y_scroll().px_3().py_2().gap_2().children(sections))
    }
}
