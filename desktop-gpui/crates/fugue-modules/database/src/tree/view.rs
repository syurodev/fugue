//! The tree as a view: the list of rows, or what stands where there are none.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, IntoElement, Render, SharedString, Window};
use gpui_component::{v_flex, Disableable as _};
use ui_kit::{button, px, waiting_rows, Banner, BannerTone, ButtonKind, ControlSize, Tokens, TEXT_SM};

use super::build::Blank;
use super::{DatabaseTree, TreeEvent};

impl DatabaseTree {
    fn blank(&self, blank: Blank, cx: &mut Context<Self>) -> AnyElement {
        let words = |text: &'static str| {
            let muted = Tokens::of(cx).fg_muted;
            div().text_size(px(TEXT_SM)).text_color(muted).child(text)
        };
        let column = v_flex().w_full().gap_2().items_start().px_3().py_2();
        match blank {
            Blank::Reading => waiting_rows("database-tree-wait", "Reading the connections\u{2026}", cx).into_any_element(),
            Blank::NoMatch => column.child(words("No match in what is loaded")).into_any_element(),
            Blank::NoConnections => {
                let withheld = self.store.read(cx).state().is_withheld(&self.workspace.0);
                let said = words("No connections yet.");
                // Not the prominent one: the slot beside has that.
                let new = button("database-tree-new", "New Connection", ButtonKind::Secondary, ControlSize::Compact)
                    .disabled(withheld)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TreeEvent::New)));
                column.child(said).child(new).into_any_element()
            }
        }
    }
}

impl Render for DatabaseTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = self
            .notice
            .clone()
            .map(|notice: SharedString| div().flex_shrink_0().px_3().pb_2().child(Banner::new(BannerTone::Danger, notice)));
        let body = match self.blank.filter(|_| self.drawn.borrow().rows.is_empty() || self.blank == Some(Blank::NoMatch)) {
            Some(blank) => self.blank(blank, cx),
            None => div().flex_1().min_h_0().w_full().px_1p5().pb_1p5().child(self.list.clone()).into_any_element(),
        };
        v_flex().flex_1().w_full().min_h_0().children(notice).child(body).child(self.menu.clone())
    }
}
