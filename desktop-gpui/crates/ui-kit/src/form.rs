//! The parts of a form (FUG-530): a label over its control with a help line and an error under it, and fields
//! that share a row while there is room.
//!
//! Owner: the Kit layer. Callers: `fugue-module-database`, `fugue-app`.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, FontWeight, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::row_icon_button;
use crate::field_note::agent_marker;
use crate::px;
use crate::theme::{Tokens, TEXT_SM};
use crate::widgets::{lucide, ICON_SM};

/// The widest a form is drawn, in the middle of a wider place, its side padding included.
const FORM_MAX_W: f32 = 640.0;

/// `content` as wide as a form is drawn, in the middle of what is left of the place beside the room a scrollbar lies
/// over: for a part that pads its own sides, as a form's header and foot do.
pub fn form_width(content: impl IntoElement) -> Div {
    div().w_full().flex_shrink_0().pr_1p5().child(div().w_full().max_w(px(FORM_MAX_W)).mx_auto().child(content))
}

/// `content` in the column a form's fields stand in: `form_width` with the form's side padding. What stands above a
/// form is put in the same column, so that their edges agree.
pub fn form_column(content: impl IntoElement) -> Div {
    form_width(div().w_full().px_3().child(content))
}

/// The height of a line of an error, which its icon is centred on.
const ERROR_LINE: f32 = 16.0;

type Dismiss = Rc<dyn Fn(&mut Window, &mut App)>;

/// A labelled control. The label stands above it; the error, when there is one, right under it.
#[derive(IntoElement)]
pub struct FormField {
    label: SharedString,
    control: AnyElement,
    help: Option<SharedString>,
    error: Option<SharedString>,
    dismiss: Option<Dismiss>,
    filled: bool,
}

impl FormField {
    pub fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self { label: label.into(), control: control.into_any_element(), help: None, error: None, dismiss: None, filled: false }
    }

    /// Puts the agent's mark beside the label while `filled`: the value is still the one the agent put there.
    pub fn filled_by_agent(mut self, filled: bool) -> Self {
        self.filled = filled;
        self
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

    /// Puts a way to close the error beside it, for one that tells of something that happened once.
    pub fn dismiss(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(Rc::new(run));
        self
    }
}

impl RenderOnce for FormField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        let dismiss = self.dismiss;
        let error = self.error.map(|text| {
            let line = field_error(text, cx);
            let Some(run) = dismiss else { return line };
            let id = SharedString::from(format!("dismiss-{}", self.label));
            let close = row_icon_button(id, Lucide::X, "Dismiss", cx, move |_, window, cx| run(window, cx));
            // The button is taller than the line: held in the line's height, it centres on the first one.
            let close = h_flex().h(px(ERROR_LINE)).flex_shrink_0().items_center().child(close);
            h_flex().w_full().gap_1().items_start().child(line.flex_1()).child(close)
        });
        let mark = self.filled.then(|| agent_marker(SharedString::from(format!("agent-mark-{}", self.label)), cx));
        let label = div().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(fg).child(self.label);
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(h_flex().flex_wrap().gap_x_2().items_center().child(label).children(mark))
            .child(self.control)
            .children(error)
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
        .child(h_flex().h(px(ERROR_LINE)).flex_shrink_0().items_center().child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(danger)))
        .child(div().flex_1().min_w_0().text_size(px(TEXT_SM)).line_height(px(ERROR_LINE)).text_color(danger).child(text.into()))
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
