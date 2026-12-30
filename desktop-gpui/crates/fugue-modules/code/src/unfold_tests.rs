use gpui::{Context, Empty, IntoElement, Render, TestAppContext};

use super::*;

#[test]
fn a_block_grows_row_by_row_and_a_long_one_only_over_a_screen() {
    let short: Vec<u32> = [0.0, 0.1, 0.5, 0.9, 1.0].iter().map(|share| rows_at(4, 30, *share)).collect();
    assert_eq!(short, [0, 0, 2, 4, 4]);
    // The first frame of a long block is all but the last screenful.
    assert_eq!([rows_at(400, 30, 0.01), rows_at(400, 30, 0.5), rows_at(400, 30, 1.0), rows_at(400, 30, 0.0)], [370, 385, 400, 0]);
}

#[test]
fn the_view_follows_a_block_that_is_above_it_and_no_other() {
    assert_eq!(held_scroll(-400.0, 20.0, true, 1, 3), -440.0);
    assert_eq!(held_scroll(-440.0, 20.0, true, 3, 0), -380.0);
    assert_eq!(held_scroll(-400.0, 20.0, false, 1, 3), -400.0);
}

#[test]
fn a_block_draws_a_bounded_number_of_lines_and_says_how_many_it_left() {
    let text = "a\u{202e}b\n".repeat(MAX_DRAWN + 7);
    let block = OldBlock::new(text.lines(), false);
    assert_eq!(block.rows() as usize, MAX_DRAWN + 1);
    // A character that reorders what is read is not drawn.
    assert_eq!(&*block.lines[0], "ab");
    assert_eq!(&*block.lines[MAX_DRAWN], "… 7 more lines: Copy has them");
}

/// Samples while it is drawn, the only time a motion may be asked.
#[derive(Default)]
struct Host {
    unfolding: Unfolding,
    shown: Vec<(u32, u32)>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.unfolding.sample(30, window, cx);
        self.shown = shown.iter().map(|shown| (shown.old_start_line, shown.rows)).collect();
        Empty
    }
}

#[gpui::test]
fn under_reduced_motion_a_block_is_there_at_once_and_a_cleared_one_is_gone(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(true);
    });
    let (host, cx) = cx.add_window_view(|_, _| Host::default());
    host.update(cx, |host, cx| {
        host.unfolding.set(vec![(1, OldBlock::new("x\ny".lines(), false))]);
        cx.notify();
    });
    cx.run_until_parked();
    host.read_with(cx, |host, _| assert_eq!(host.shown, [(1, 2)]));
    host.update(cx, |host, cx| {
        host.unfolding.clear();
        cx.notify();
    });
    cx.run_until_parked();
    host.read_with(cx, |host, _| assert!(host.shown.is_empty()));
}
