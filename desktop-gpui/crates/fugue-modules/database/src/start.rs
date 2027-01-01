//! The start page of the slot: nothing is open in it. The connections are in the sidebar; from here a new one is
//! made, and the sidebar that does not show them is asked for.

use fugue_store::DbWithheld;
use gpui::prelude::*;
use gpui::{div, AnyElement, Context};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{button, Banner, BannerTone, ButtonKind, ControlSize, EmptyState};

use crate::slot::{DatabaseSlot, SlotEvent};
use crate::words::withheld_list;

impl DatabaseSlot {
    pub(crate) fn start(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let why: Option<DbWithheld> = self.store.read(cx).state().withheld(&self.workspace.0);
        let new = button("database-new", "New Connection", ButtonKind::Primary, ControlSize::Compact)
            .disabled(why.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.new_connection(window, cx)))
            .debug_selector(|| "database-new".into());
        let show = (!self.listed_beside).then(|| {
            button("database-show", "Show Connections", ButtonKind::Secondary, ControlSize::Compact)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SlotEvent::ShowConnections)))
                .debug_selector(|| "database-show".into())
        });
        let actions = h_flex().flex_wrap().gap_2().justify_center().children(show).child(new);
        let mut state = EmptyState::new(Lucide::Database, "Nothing open here").action(actions);
        if let Some(why) = why {
            state = state.description(withheld_list(why));
        }
        let failed = self.failure.clone().map(|(title, why)| {
            let banner = Banner::new(BannerTone::Danger, why).title(title);
            div().child(banner).debug_selector(|| "database-not-done".into())
        });
        let column = v_flex().size_full().min_h_0().items_center().justify_center().gap_3().p_3();
        div().flex_1().min_h_0().size_full().child(column.children(failed).child(state)).into_any_element()
    }
}
