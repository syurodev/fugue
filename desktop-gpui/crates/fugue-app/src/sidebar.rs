//! Sidebar island: the content of the selected rail section. Each is a header, a bar under it and a list that takes
//! the rest (`framed`): Sessions has the filter with the new-session button and the session tree, Database the filter
//! and the tree of connections (FUG-529). The trees are the modules' views; the other sections come with their
//! modules. Mirrors `desktop/src/renderer/frame/Sidebar.tsx` and the Kit's `SidebarShell`.

use fugue_module_database::TreeEvent;
use fugue_store::{SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
use gpui::prelude::*;
use gpui::{div, App, ClickEvent, Context, Div, DragMoveEvent, FontWeight, IntoElement, Pixels, Stateful, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{icon_button, island, no_click, screen_px, search_input, ButtonKind, ControlSize, Leaves, Swap, Tokens};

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

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        // Behind the vault gate, no view state or layout toggles are permitted.
        if self.gated(cx) {
            return;
        }
        self.sidebar_open = !self.sidebar_open;
        // A card hangs on a row of the sidebar: it does not outlive it.
        self.tree.update(cx, |tree, cx| tree.dismiss_card(cx));
        self.sync_modules(cx);
        cx.notify();
    }

    /// The one way the section changes. A card of the session tree hangs on a row of it: it does not outlive the
    /// Sessions section.
    pub(crate) fn set_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section == Section::Sessions && section != Section::Sessions {
            self.tree.update(cx, |tree, cx| tree.dismiss_card(cx));
        }
        self.section = section;
    }

    /// The sidebar may show another section than `was`. One chosen with the pointer moves in as a module does; the
    /// keyboard's is instant.
    pub(crate) fn section_changed(&mut self, moves: bool, was: Section, cx: &mut Context<Self>) {
        if self.section == was {
            return;
        }
        // Database stands under Sessions in the rail.
        let below = self.section == Section::Database;
        let (now, reduced) = (cx.background_executor().now(), cx.reduce_motion());
        let earlier = self.section_swap.take();
        self.section_swap = moves.then(|| match earlier {
            None => (Swap::new(now, below), was),
            // A change during a change goes on from what is on screen.
            Some((swap, from)) => {
                let (swap, leaves) = swap.onto(now, from == self.section, below, reduced);
                (swap, if leaves == Leaves::Earlier { from } else { was })
            }
        });
    }

    pub fn render_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.section_content(window, cx);
        island(cx)
            .w(self.sidebar_width(window))
            .flex_shrink_0()
            // Anything in the sidebar holds the focus under this handle, which a hidden sidebar gives up.
            .track_focus(&self.sidebar_focus)
            .child(self.reveal.content(content))
    }

    /// The section's frame, and under a change of section the one that leaves.
    fn section_content(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let arriving = self.section_view(self.section, cx);
        // A section is drawn once: one changed back by another way than a press just shows.
        let leaving = self.section_swap.as_ref().filter(|(_, from)| *from != self.section);
        let moving = leaving.and_then(|(swap, from)| swap.at(window, cx).map(|at| (at, *from)));
        let Some((at, from)) = moving else { return arriving };
        let under = (at.leaving > 0.0).then(|| div().absolute().inset_0().opacity(at.leaving).child(self.section_view(from, cx)));
        // Over what leaves and under what arrives: nothing falls through to what is going.
        let held = div().absolute().inset_0().occlude();
        let shift = f32::from(at.shift);
        let over = div().absolute().left_0().right_0().top(screen_px(shift)).bottom(screen_px(-shift));
        let over = over.opacity(at.arriving).child(arriving);
        div().relative().size_full().min_h_0().overflow_hidden().children(under).child(held).child(over)
    }

    fn section_view(&self, section: Section, cx: &mut Context<Self>) -> Div {
        match section {
            Section::Database => self.database_sidebar(cx),
            // A section with no view is never selected (`Section::has_view`), so Sessions is the other one.
            Section::Sessions | Section::Workitems | Section::Api | Section::ArgoCd => self.sessions_sidebar(cx),
        }
    }

    fn sessions_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let actions = h_flex().gap_1().child(self.view_menu(cx)).child(
            icon_button("new-workspace", ButtonKind::Ghost, Lucide::Plus, "New workspace", ControlSize::Compact, cx, no_click)
                .disabled(true),
        );
        // The filter takes what is left; New session is a square of its height beside it.
        let new_session = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.new_session(cx));
        let toolbar = h_flex().child(div().flex_1().min_w_0().child(search_input(&self.filter, ControlSize::Compact, cx))).child(
            icon_button("new-session", ButtonKind::Secondary, Lucide::SquarePen, "New session", ControlSize::Compact, cx, new_session),
        );
        framed("Workspaces", actions, toolbar, self.tree.clone(), cx)
    }

    fn database_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let tree = self.database_tree.read(cx);
        let (filter, workspace) = (tree.filter().clone(), tree.workspace_id().to_owned());
        // With only names known nothing is made or changed.
        let withheld = self.store.read(cx).database().read(cx).state().is_withheld(&workspace);
        let new = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| this.tree_asked(&TreeEvent::New, window, cx));
        let add = icon_button("database-add", ButtonKind::Ghost, Lucide::Plus, "New Connection", ControlSize::Compact, cx, new);
        let toolbar = h_flex().child(div().flex_1().min_w_0().child(search_input(&filter, ControlSize::Compact, cx)));
        let add = add.disabled(withheld).debug_selector(|| "database-add".into());
        framed("Database", add, toolbar, self.database_tree.clone(), cx)
    }
}

/// The frame of a sidebar section: a title with its actions, the bar under it and the list that takes the rest.
fn framed(title: &'static str, actions: impl IntoElement, toolbar: Div, list: impl IntoElement, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let header = h_flex()
        .h(px(40.0))
        .flex_shrink_0()
        .px_3()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(t.border_subtle)
        .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child(title))
        .child(actions);
    let toolbar = toolbar.flex_shrink_0().gap_2().px_3().pt_3().pb_2();
    v_flex().size_full().min_h_0().child(header).child(toolbar).child(list)
}
