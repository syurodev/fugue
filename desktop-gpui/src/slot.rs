//! Slot islands: a header row (icon, title, subtitle, actions) over a body (a placeholder unless one is given).
//! Mirrors `desktop/src/kit/SlotContainer.tsx` and `SlotHeaderActions.tsx`.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, FontWeight, IntoElement, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use crate::island;
use crate::sample_data::{Pane, PaneIcon};
use crate::theme::Tokens;
use crate::widgets::{icon_button, lucide, no_click, ICON_SM};

const ACTIONS: [(&str, Lucide, &str); 4] = [
    ("split", Lucide::Columns2, "Split"),
    ("maximize", Lucide::Maximize2, "Maximize"),
    ("more", Lucide::Ellipsis, "More"),
    ("close", Lucide::X, "Close"),
];

pub fn slot(index: usize, pane: &Pane, body: Option<AnyElement>, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let (fg, subtle, border) = (t.fg, t.fg_subtle, t.border_subtle);
    let kind_icon = match pane.icon {
        PaneIcon::Session => Lucide::MessageSquare,
        PaneIcon::Inbox => Lucide::Inbox,
    };

    let header = h_flex()
        .h(px(40.0))
        .flex_shrink_0()
        .px_4()
        .gap_2()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(border)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .min_w_0()
                .child(lucide(kind_icon, ICON_SM, cx))
                .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(SharedString::from(pane.title)))
                .child(div().text_size(px(11.0)).text_color(subtle).child(SharedString::from(pane.subtitle))),
        )
        .child(
            h_flex().gap(px(2.0)).items_center().children(
                ACTIONS
                    .into_iter()
                    .map(|(name, icon, label)| icon_button(format!("slot-{index}-{name}"), icon, label, ICON_SM, 24.0, cx, no_click)),
            ),
        );

    let body = body.unwrap_or_else(|| {
        div().flex_1().p_4().text_size(px(13.0)).text_color(t.fg_muted).child(SharedString::from(pane.body)).into_any_element()
    });

    let mut el = island(cx).flex_1().min_w_0().child(header).child(body);
    el.style().flex_grow = Some(pane.weight);
    el
}
