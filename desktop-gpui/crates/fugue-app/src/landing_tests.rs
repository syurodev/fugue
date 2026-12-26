//! A user message the view goes to keeps 64 dp of the item before it in sight (FUG-645), in a real layout.

use fugue_module_session::TranscriptView;
use fugue_store::{SessionStore, Transcript};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::sample_data;

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn open(cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let transcript = cx.new(|cx| Transcript::demo_host_rows(sample_data::ACTIVE_SESSION_ID, cx));
        let approvals = store.read(cx).approvals().clone();
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(500.0)));
    draw(cx);
    (shown.unwrap(), cx)
}

fn write(transcript: &Entity<Transcript>, id: &str, lines: usize, cx: &mut VisualTestContext) {
    let text = "A line of the reply.\n\n".repeat(lines);
    transcript.update(cx, |t, cx| t.demo_write(id, text, cx));
    draw(cx);
}

/// The rows of the demo, by type.
fn rows(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    transcript.read_with(cx, |t, _| t.rows().unwrap().rows().iter().map(|row| (row.key.clone(), row.r#type.clone())).collect())
}

/// Sends the view to the row at `ix` and says how far below the top of the view it stands (the list starts at the top
/// of the window here).
fn land(transcript: &Entity<Transcript>, ix: usize, cx: &mut VisualTestContext) -> f32 {
    transcript.update(cx, |t, cx| t.land_on(ix, cx));
    draw(cx);
    let key = rows(transcript, cx)[ix].0.clone();
    let selector: &'static str = Box::leak(format!("transcript-row:{key}").into_boxed_str());
    f32::from(cx.debug_bounds(selector).unwrap().top())
}

#[gpui::test]
fn a_message_keeps_64_dp_of_a_tall_or_a_short_item_before_it(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    let all = rows(&transcript, cx);
    let ix = all.iter().rposition(|(_, kind)| kind == "user").unwrap();
    write(&transcript, "a2", 40, cx);
    let before = all[ix - 1].0.clone();
    for lines in [30, 1] {
        write(&transcript, &before, lines, cx);
        assert_eq!(land(&transcript, ix, cx).round(), 64.0, "{lines} lines before it");
        draw(cx);
        let following = transcript.read_with(cx, |t, cx| t.scroller().read(cx).is_following_tail());
        assert!(!following);
    }
    land(&transcript, 0, cx);
    let top = transcript.read_with(cx, |t, cx| t.scroller().read(cx).logical_scroll_top());
    assert_eq!((top.item_ix, top.offset_in_item), (0, screen_px(0.0)), "nothing comes before the first row");
}
