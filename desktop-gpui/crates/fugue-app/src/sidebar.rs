//! Sidebar island: the content of the selected rail section. Sessions is a header, the filter field with the
//! new-session button beside it, and the session tree (the tree is the session module's view); the other sections come with their modules. Mirrors
//! `desktop/src/renderer/frame/Sidebar.tsx` and the Kit's `SidebarShell`.

use fugue_store::{SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
use gpui::prelude::*;
use gpui::{div, ClickEvent, Context, Div, DragMoveEvent, FontWeight, IntoElement, Pixels, Stateful, StyleRefinement, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{icon_button, island, no_click, search_input, ButtonKind, ControlSize, Tokens};

use crate::frame::AppFrame;
use crate::grid_view::{gutter_bar, NoGhost, GAP};
use crate::modules::Section;
use ui_kit::{px, scale};

/// The width the sidebar opens at, in design pixels.
const SIDEBAR_WIDTH: f32 = 260.0;
/// The most of the window the sidebar takes: at a large text size the slots keep the larger share.
const SIDEBAR_SHARE: f32 = 0.3;
/// The same for a width the user chose.
const CHOSEN_SHARE: f32 = 0.4;

/// The drag of the gap right of the sidebar.
struct SidebarEdge;

impl AppFrame {
    /// The sidebar's filter is the app's (the host filters the one tree every window draws): a window whose input does not show
    /// the text now in force takes it, so another window's filter is not hidden behind an empty field. Both sides are compared
    /// trimmed, as the store trims the query, so inputs that differ only in spaces never set each other. The tree's selection and
    /// the filter are the app's too: the window that acted last decides them.
    pub(crate) fn mirror_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.store.read(cx).tree().query().to_owned();
        if self.filter.read(cx).value().trim() != query {
            self.filter.update(cx, |filter, cx| filter.set_value(query, window, cx));
        }
    }

    /// The width the sidebar has in this window, which it keeps while it slides.
    pub(crate) fn sidebar_width(&self, window: &Window) -> Pixels {
        let (width, share) = match self.sidebar_chosen {
            Some(width) => (width, CHOSEN_SHARE),
            None => (SIDEBAR_WIDTH, SIDEBAR_SHARE),
        };
        px(width).min(window.viewport_size().width * share)
    }

    /// The gap right of the sidebar, as wide as the one between two slots; dragging it resizes the sidebar.
    pub(crate) fn sidebar_edge(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        gutter_bar("sidebar-edge", true, Tokens::of(cx).selected_wash).on_drag(SidebarEdge, |_, _, _, cx| cx.new(|_| NoGhost)).on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<SidebarEdge>, window, cx| {
                this.drag_sidebar(event.event.position.x, window, cx);
            }),
        )
    }

    /// Puts the sidebar's right edge half a gap left of the pointer, inside the limits.
    fn drag_sidebar(&mut self, pointer: Pixels, window: &Window, cx: &mut Context<Self>) {
        let left = self.area_bounds.get().origin.x;
        let widest = (f32::from(window.viewport_size().width) * CHOSEN_SHARE / scale()).min(SIDEBAR_WIDTH_MAX);
        let width = (f32::from(pointer - left) / scale() - GAP / 2.0).min(widest).max(SIDEBAR_WIDTH_MIN).round();
        if self.sidebar_chosen != Some(width) {
            self.sidebar_chosen = Some(width);
            self.layout.update(cx, |layout, cx| layout.set_sidebar_width(width, cx));
            cx.notify();
        }
    }

    pub fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.section {
            // A section with no view is never selected (`Section::has_view`), so only Sessions is reached.
            Section::Sessions | Section::Files | Section::Workitems | Section::Api | Section::Database | Section::ArgoCd => {
                self.sessions_sidebar(window, cx)
            }
        }
    }

    fn sessions_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx);
        let (fg, border) = (t.fg, t.border_subtle);

        let header = h_flex()
            .h(px(40.0))
            .flex_shrink_0()
            .px_3()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(border)
            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Workspaces"))
            .child(
                h_flex().gap_1().child(self.view_menu(cx)).child(
                    icon_button("new-workspace", ButtonKind::Ghost, Lucide::Plus, "New workspace", ControlSize::Compact, cx, no_click)
                        .disabled(true),
                ),
            );

        // The filter takes what is left; New session is a square of its height beside it.
        let new_session = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.new_session(cx));
        let toolbar = h_flex()
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .pt_3()
            .pb_2()
            .child(div().flex_1().min_w_0().child(search_input(&self.filter, ControlSize::Compact, cx)))
            .child(icon_button(
                "new-session",
                ButtonKind::Secondary,
                Lucide::SquarePen,
                "New session",
                ControlSize::Compact,
                cx,
                new_session,
            ));

        let content = v_flex()
            .size_full()
            .min_h_0()
            .child(header)
            .child(toolbar)
            .child(self.tree.clone().cached(StyleRefinement::default().flex_1().min_h_0().w_full()));
        island(cx)
            .w(self.sidebar_width(window))
            .flex_shrink_0()
            // Anything in the sidebar holds the focus under this handle, which a hidden sidebar gives up.
            .track_focus(&self.sidebar_focus)
            .child(self.reveal.content(content))
    }
}
