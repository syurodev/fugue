//! The drawing of the model panel (FUG-607): the tabs and the quiet filter, the rows, and the effort pinned under them.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Div, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::VendorKind;
use ui_kit::{
    lucide, panel_row, panel_tabs, px, ring_room, text_input, ControlSize, PanelTab, Tokens, ICON_SM, PANEL_GAP, PANEL_INSET, PANEL_PAD,
    PANEL_ROW_H, TEXT_SM,
};

use crate::agent_rows::Item;
use crate::composer::Composer;
use crate::composer_filter::{filter_header, HEADER_GAP, HEADER_H};

/// The list never shrinks under this: in a very short window the panel clips instead.
const MIN_LIST_H: f32 = 2.0 * PANEL_ROW_H;

impl Composer {
    /// The panel's natural height, and its content laid out at whatever height it gets: only the list gives way.
    pub(crate) fn agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (f32, Div) {
        let view = self.agent_view(cx);
        let tab = self.agent_tab(&view.agent);
        let list_h: f32 = view.list.iter().map(Item::height).sum();

        let selected = view.agent.groups.iter().position(|g| Some(g.vendor) == tab);
        let tabs = view
            .agent
            .groups
            .iter()
            .map(|g| PanelTab {
                label: g.title.clone().into(),
                off: (view.agent.session && Some(g.vendor) != view.agent.vendor).then(|| "A running session keeps its vendor".into()),
            })
            .collect();
        let vendors: Vec<VendorKind> = view.agent.groups.iter().map(|g| g.vendor).collect();
        let this = cx.weak_entity();
        let pick = move |ix: usize, _: &mut Window, cx: &mut gpui::App| {
            if let Some(vendor) = vendors.get(ix).copied() {
                this.update(cx, |this, cx| this.pick_tab(vendor, cx)).ok();
            }
        };
        let tabs = panel_tabs("composer-vendor", tabs, selected, pick, cx);
        let header = filter_header(tabs, &self.panels.search, "Filter models", true, cx);

        let rows: Vec<AnyElement> = view.list.iter().enumerate().map(|(at, item)| self.agent_row(at, item, cx)).collect();
        let list = ring_room(v_flex())
            .id("composer-model-list")
            .flex_1()
            .min_h(px(MIN_LIST_H.min(list_h)))
            .overflow_y_scroll()
            .track_scroll(&self.panels.scroll)
            .children(rows);

        if view.agent.effort.is_none() {
            self.panels.effort_preview = None;
        }
        let effort = view.agent.effort.as_ref().map(|e| self.effort_section(e, window, cx));
        let (effort_h, effort) = effort.map_or((0.0, None), |(height, section)| (height, Some(section)));
        let natural = 2.0 * PANEL_PAD + HEADER_H + HEADER_GAP + list_h + effort_h;
        let content = v_flex().size_full().p(px(PANEL_PAD)).child(header).child(list).children(effort);
        (natural, div().flex().flex_col().child(content))
    }

    fn agent_row(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx).clone();
        let cursor = self.panels.cursor == Some(at);
        let line = div().w_full().h(px(item.height())).flex_shrink_0();
        let words = |text: String| {
            line_at(item.height()).px(px(PANEL_INSET)).text_size(px(TEXT_SM)).text_color(t.fg_muted).child(div().truncate().child(text))
        };
        let face = || h_flex().w_full().items_center().gap(px(PANEL_GAP));
        let name = |text: &str| div().flex_1().min_w_0().truncate().child(text.to_owned());
        match item {
            Item::Reason(reason) => words(reason.clone()).into_any_element(),
            Item::Empty => words("No model matches.".into()).into_any_element(),
            Item::Model { id, label, sub, checked, enabled } => {
                let mark = div().w(px(ICON_SM)).flex_shrink_0();
                let mark = mark.when(*checked, |el| el.child(lucide(Lucide::Check, ICON_SM, cx).text_color(t.fg)));
                let face = face()
                    .text_color(if *enabled { t.fg } else { t.fg_muted })
                    .child(name(label))
                    .when(!sub.is_empty(), |el| {
                        el.child(div().max_w_1_2().truncate().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(sub.clone()))
                    })
                    .child(mark);
                let spoken = if *checked { format!("{label}, selected") } else { label.clone() };
                let id = id.clone();
                line.child(
                    panel_row(("composer-model-row", at), spoken, PANEL_ROW_H, cursor, *enabled, face, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_agent_model(id.clone(), cx))),
                )
                .into_any_element()
            }
            Item::More { open } => {
                let open = *open;
                let icon = if open { Lucide::ChevronDown } else { Lucide::ChevronRight };
                let face = face().text_color(t.fg_muted).child(name("More models")).child(lucide(icon, ICON_SM, cx));
                let spoken = if open { "More models, shown" } else { "More models, folded" };
                line.child(
                    panel_row("composer-more-models", spoken, PANEL_ROW_H, cursor, true, face, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.show_more(!open, cx))),
                )
                .into_any_element()
            }
            Item::Custom { editing: false } => line
                .child(
                    panel_row("composer-custom", "Custom model…", PANEL_ROW_H, cursor, true, face().child(name("Custom model…")), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.edit_custom(window, cx))),
                )
                .into_any_element(),
            Item::Custom { editing: true } => {
                line.py(px(2.0)).child(text_input(&self.panels.custom, ControlSize::Default)).into_any_element()
            }
        }
    }
}

fn line_at(height: f32) -> Div {
    div().h(px(height)).w_full().flex_shrink_0().flex().flex_col().justify_center()
}
