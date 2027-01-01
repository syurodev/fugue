//! The colours a user may give a thing, as they are stored (`#rrggbb` or nothing), and the row that picks one
//! (FUG-530). These colours are data the user chose, not the theme's: this is the one place that lists them and
//! turns the text into a colour.
//!
//! Owner: the Kit layer. Callers: `fugue-module-database`.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, rgb, App, Div, ElementId, Hsla, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, Disableable as _, Selectable as _};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::Tokens;
use crate::widgets::{lucide, ICON_SM};

/// The choices: a name and the stored text.
pub const SWATCHES: [(&str, &str); 8] = [
    ("Red", "#ef4444"),
    ("Orange", "#f97316"),
    ("Yellow", "#eab308"),
    ("Green", "#22c55e"),
    ("Teal", "#14b8a6"),
    ("Blue", "#3b82f6"),
    ("Violet", "#8b5cf6"),
    ("Pink", "#ec4899"),
];

const SWATCH: f32 = 28.0;
const DOT: f32 = 16.0;

/// A stored colour, or nothing for text that is not `#rrggbb`.
pub fn swatch_color(stored: &str) -> Option<Hsla> {
    let digits = stored.strip_prefix('#').filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    u32::from_str_radix(digits, 16).ok().map(|value| rgb(value).into())
}

/// The mark of a colour beside a name. It keeps its room with no colour, so names stay in one line.
pub fn color_dot(stored: &str, size: f32) -> Div {
    let dot = div().size(px(size)).flex_shrink_0().rounded_full();
    match swatch_color(stored) {
        Some(color) => dot.bg(color),
        None => dot,
    }
}

type Pick = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// A row of round choices with "no colour" first. The chosen one has a ring and a centre mark.
#[derive(IntoElement)]
pub struct SwatchPicker {
    id: SharedString,
    chosen: SharedString,
    on_pick: Pick,
    disabled: bool,
}

impl SwatchPicker {
    pub fn new(
        id: impl Into<SharedString>,
        chosen: impl Into<SharedString>,
        on_pick: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), chosen: chosen.into(), on_pick: Rc::new(on_pick), disabled: false }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn swatch(&self, at: usize, name: SharedString, stored: SharedString, cx: &App) -> Button {
        let t = Tokens::of(cx);
        let chosen = self.chosen.eq_ignore_ascii_case(&stored);
        let (ring, canvas, line) = (t.fg, t.canvas_bg, t.border_subtle);
        let face = match swatch_color(&stored) {
            Some(color) => {
                let face = div().size(px(DOT)).flex_shrink_0().rounded_full().bg(color).flex().items_center().justify_center();
                face.when(chosen, |face| face.child(div().size(px(DOT * 0.375)).rounded_full().bg(canvas)))
            }
            None => div().size(px(DOT)).flex_shrink_0().flex().items_center().justify_center().child(lucide(Lucide::Ban, ICON_SM, cx)),
        };
        let (on_pick, value) = (self.on_pick.clone(), stored);
        Button::new(ElementId::from(SharedString::from(format!("{}-{at}", self.id))))
            .ghost()
            .w(px(SWATCH))
            .h(px(SWATCH))
            .p_0()
            .rounded_full()
            .border_2()
            .border_color(if chosen { ring } else { line.opacity(0.0) })
            .accessibility_label(name.clone())
            .tooltip(name)
            .selected(chosen)
            .disabled(self.disabled)
            .on_click(move |_, window, cx| on_pick(&value, window, cx))
            .child(face)
    }
}

impl RenderOnce for SwatchPicker {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut choices: Vec<(SharedString, SharedString)> = vec![("No color".into(), SharedString::default())];
        choices.extend(SWATCHES.iter().map(|(name, stored)| (SharedString::from(*name), SharedString::from(*stored))));
        // A colour another client stored stays a choice, so that it is seen and kept.
        if swatch_color(&self.chosen).is_some() && !choices.iter().any(|(_, s)| s.eq_ignore_ascii_case(&self.chosen)) {
            choices.push(("Custom color".into(), self.chosen.clone()));
        }
        let buttons: Vec<Button> = choices.into_iter().enumerate().map(|(at, (name, stored))| self.swatch(at, name, stored, cx)).collect();
        h_flex().w_full().flex_wrap().gap_1().children(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_six_digit_colour_is_painted() {
        for (_, stored) in SWATCHES {
            assert!(swatch_color(stored).is_some(), "{stored}");
        }
        for odd in ["", "red", "#fff", "#12345g", "#1234567", "123456", "#+12345", "#é1234"] {
            assert!(swatch_color(odd).is_none(), "{odd}");
        }
    }
}
