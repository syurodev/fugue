//! Old lines of a place a fold has hidden are not drawn over what is in view (FUG-496).

use std::rc::Rc;

use gpui::{div, Bounds, Context, Pixels, TestAppContext, VisualTestContext};

use super::*;
use crate::{MarkHandlers, Place};

struct Folding {
    text: Option<CodeText>,
}

impl Render for Folding {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let marked = self.text.as_ref().map(|text| {
            let handlers = MarkHandlers { block: Rc::new(|_, _, _| gpui::Empty.into_any_element()), press: Rc::new(|_, _, _| {}) };
            div().relative().size_full().child(text.view("file")).child(text.marks_layer(handlers))
        });
        div().size(gpui::px(600.0)).children(marked)
    }
}

/// The red line of a place above buffer line `row` of a function folded to its first and last line.
fn red_line(row: usize, cx: &mut TestAppContext) -> Option<gpui::Pixels> {
    folded_at(row, cx).0.map(|line| line.center().y)
}

/// The red line's area, and where the editor's number column starts and ends.
fn folded_at(row: usize, cx: &mut TestAppContext) -> (Option<Bounds<Pixels>>, (Pixels, Pixels)) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (host, cx) = cx.add_window_view(|_, _| Folding { text: None });
    let code = "fn a() {\n    one();\n    two();\n    three();\n}\nfn b() {}\n";
    host.update_in(cx, |host, window, cx| host.text = Some(CodeText::new("rust", code, 0, window, cx)));
    let drawn = |cx: &mut VisualTestContext| {
        for _ in 0..4 {
            frame(cx);
        }
    };
    drawn(cx);
    let folded = host.update(cx, |host, cx| {
        let text = host.text.as_mut().unwrap();
        text.set_marks(Rc::from([]), vec![Place { id: 1, row, rows: 2, open: true }], cx);
        text.state.update(cx, |state, cx| state.set_folded(0, true, cx))
    });
    assert!(folded, "nothing to fold");
    drawn(cx);
    let column = host.read_with(cx, |host, cx| {
        let state = host.text.as_ref().unwrap().state.read(cx);
        let left = state.input_bounds().origin.x;
        (left, left + state.line_number_width() - gpui::px(24.0))
    });
    (cx.debug_bounds("deleted-line"), column)
}

#[gpui::test]
fn a_place_inside_a_fold_is_not_drawn_and_one_under_its_head_stays_there(cx: &mut TestAppContext) {
    assert_eq!(red_line(2, cx), None, "inside");
    let under_head = red_line(1, cx);
    let at_top = red_line(0, cx);
    let (Some(under), Some(top)) = (under_head, at_top) else { panic!("{under_head:?} {at_top:?}") };
    // One row lower than the start of the file.
    let row = f32::from(under - top);
    assert!(row > 10.0 && row < 30.0, "{row}");
}

#[gpui::test]
fn the_red_line_takes_a_press_in_the_whole_number_column_and_no_further(cx: &mut TestAppContext) {
    let (Some(area), (left, right)) = folded_at(0, cx) else { panic!("no red line") };
    // The numbers end 24 px before the text; the fold chevron is in between.
    // Within the rounding of a layout to whole pixels.
    let near = |one: Pixels, other: Pixels| (one - other).abs() < gpui::px(1.0);
    assert!(near(area.left(), left) && near(area.right(), right), "{area:?}, {left:?}..{right:?}");
}
