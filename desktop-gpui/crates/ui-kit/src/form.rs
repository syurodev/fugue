//! The parts of a form (FUG-530): a label over its control with a help line and an error under it, and fields
//! that share a row while there is room.
//!
//! Owner: the Kit layer. Callers: `fugue-module-database`.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, FontWeight, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, TEXT_SM};
use crate::widgets::{lucide, ICON_SM};

/// A labelled control. The label stands above it; the error, when there is one, right under it.
#[derive(IntoElement)]
pub struct FormField {
    label: SharedString,
    control: AnyElement,
    help: Option<SharedString>,
    error: Option<SharedString>,
}

impl FormField {
    pub fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self { label: label.into(), control: control.into_any_element(), help: None, error: None }
    }

    /// A sentence under the control.
    pub fn help(mut self, text: impl Into<SharedString>) -> Self {
        self.help = Some(text.into());
        self
    }

    /// What is wrong with the value and what to do. It has an icon, so it does not rest on the colour.
    pub fn error(mut self, text: Option<impl Into<SharedString>>) -> Self {
        self.error = text.map(Into::into);
        self
    }
}

impl RenderOnce for FormField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(div().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(fg).child(self.label))
            .child(self.control)
            .children(self.error.map(|text| field_error(text, cx)))
            .children(self.help.map(|text| div().text_size(px(TEXT_SM)).text_color(muted).child(text)))
    }
}

/// An error line on its own, for a control that draws its own label.
pub fn field_error(text: impl Into<SharedString>, cx: &App) -> Div {
    let danger = Tokens::of(cx).tone_danger.fg;
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_1()
        .child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(danger).flex_shrink_0())
        .child(div().flex_1().min_w_0().text_size(px(TEXT_SM)).text_color(danger).child(text.into()))
}

/// Fields beside each other, each with its share of the width; one under the other when `stacked`.
pub fn field_row(stacked: bool, cells: impl IntoIterator<Item = (f32, AnyElement)>) -> Div {
    if stacked {
        return v_flex().w_full().gap_3().children(cells.into_iter().map(|(_, cell)| cell));
    }
    let cells = cells.into_iter().map(|(share, cell)| {
        let mut held = div().flex_basis(gpui::relative(share)).min_w_0().child(cell);
        held.style().flex_grow = Some(1.0);
        held.style().flex_shrink = Some(1.0);
        held
    });
    h_flex().w_full().items_start().gap_3().children(cells)
}
