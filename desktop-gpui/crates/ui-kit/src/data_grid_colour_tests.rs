//! The contrast of the grid's colours (WCAG 2), in both themes, on every fill a cell or a header can stand on.

use gpui::{Hsla, Rgba, TestAppContext};
use gpui_component::ThemeMode;

use crate::theme::Tokens;

/// `over` as it is seen on the opaque `under`.
fn on(under: Rgba, over: Hsla) -> Rgba {
    let over = Rgba::from(over);
    let mix = |u: f32, o: f32| o * over.a + u * (1.0 - over.a);
    Rgba { r: mix(under.r, over.r), g: mix(under.g, over.g), b: mix(under.b, over.b), a: 1.0 }
}

fn luminance(c: Rgba) -> f32 {
    let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn ratio(fg: Hsla, bg: Rgba) -> f32 {
    let (a, b) = (luminance(on(bg, fg)), luminance(bg));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[gpui::test]
fn text_and_marks_hold_their_contrast_on_every_fill(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            crate::apply(mode, cx);
            let t = Tokens::of(cx);
            let canvas = Rgba::from(t.canvas_bg);
            let hovered = on(canvas, t.fill_soft);
            // A cell: plain, hovered, selected with and without the keyboard, and both at once.
            let mut cells = vec![("canvas", canvas), ("hover", hovered)];
            for (name, fill) in [("selected", t.cell.selected), ("unfocused", t.selected_wash)] {
                cells.push((name, on(canvas, fill)));
                cells.push((name, on(hovered, fill)));
            }
            let c = t.cell;
            for (bg_name, bg) in &cells {
                for (name, fg) in [("normal", c.normal), ("null", c.null), ("empty", c.empty), ("muted", c.muted), ("error", c.error)] {
                    let got = ratio(fg, *bg);
                    assert!(got >= 4.5, "{mode:?} {name} on {bg_name}: {got:.2}");
                }
                for (name, fg) in [("pill", c.pill), ("cut mark", t.fg_subtle), ("ring", c.ring)] {
                    let got = ratio(fg, *bg);
                    assert!(got >= 3.0, "{mode:?} {name} on {bg_name}: {got:.2}");
                }
            }
            // A header: the name, the type line and the sort mark, on its own fill, selected and under the pointer.
            let head = Rgba::from(t.surface_base);
            for (bg_name, fill) in
                [("header", head), ("selected header", on(head, t.cell.selected)), ("unfocused", on(head, t.selected_wash))]
            {
                let quiet = if bg_name == "header" { t.fg_subtle } else { t.fg_muted };
                for bg in [fill, on(fill, t.fill_soft)] {
                    assert!(ratio(t.fg, bg) >= 4.5, "{mode:?} name on {bg_name}");
                    let mark = ratio(t.fg_subtle, bg);
                    assert!(mark >= 3.0, "{mode:?} sort mark on {bg_name}: {mark:.2}");
                }
                let got = ratio(quiet, fill);
                assert!(got >= 4.5, "{mode:?} type line on {bg_name}: {got:.2}");
            }
        }
    });
}
