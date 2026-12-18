//! Slot islands: a header row (icon, title, subtitle, actions) over a body (a placeholder unless one is given).
//! Mirrors `desktop/src/kit/SlotContainer.tsx` and `SlotHeaderActions.tsx`.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, FontWeight, IntoElement, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use fugue_kit::{icon_button, island, lucide, no_click, ButtonKind, ControlSize, Tokens, ICON_SM};

use crate::sample_data::PaneIcon;

const ACTIONS: [(&str, Lucide, &str); 4] = [
    ("split", Lucide::Columns2, "Split"),
    ("maximize", Lucide::Maximize2, "Maximize"),
    ("more", Lucide::Ellipsis, "More"),
    ("close", Lucide::X, "Close"),
];

/// What a slot header shows; the demo builds it from the static sample, the live app from the selected session.
pub struct PaneView {
    pub icon: PaneIcon,
    pub title: SharedString,
    pub subtitle: SharedString,
    pub body: SharedString,
    pub weight: f32,
    /// A module's own header buttons, drawn before the slot's (Accounts puts Refresh here).
    pub extra: Option<AnyElement>,
}

pub fn slot(index: usize, pane: &mut PaneView, body: Option<AnyElement>, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let (fg, subtle, border) = (t.fg, t.fg_subtle, t.border_subtle);
    let kind_icon = match pane.icon {
        PaneIcon::Session => Lucide::MessageSquare,
        PaneIcon::Inbox => Lucide::Inbox,
        PaneIcon::Accounts => Lucide::CircleUser,
        PaneIcon::Vault => Lucide::KeyRound,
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
                .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(pane.title.clone()))
                .child(div().text_size(px(11.0)).text_color(subtle).child(pane.subtitle.clone())),
        )
        .child(h_flex().gap(px(2.0)).items_center().children(pane.extra.take()).children(ACTIONS.into_iter().map(
            |(name, icon, label)| {
                icon_button(format!("slot-{index}-{name}"), ButtonKind::Ghost, icon, label, ControlSize::Compact, cx, no_click)
            },
        )));

    let body =
        body.unwrap_or_else(|| div().flex_1().p_4().text_size(px(13.0)).text_color(t.fg_muted).child(pane.body.clone()).into_any_element());

    let mut el = island(cx).flex_1().min_w_0().child(header).child(body);
    el.style().flex_grow = Some(pane.weight);
    el
}
