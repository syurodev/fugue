//! The scripted turn of the live demo in a real layout (FUG-643): it plays to its end on the path real answers take,
//! and the line a reader is on is measured at every step. `--nocapture` prints the table of the baseline.

use std::time::Duration;

use fugue_module_session::TranscriptView;
use fugue_store::{DemoReader, SessionStore, Transcript};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

const SESSION: &str = "demo-turn";
const HEIGHT: f32 = 700.0;
const TICK: Duration = Duration::from_millis(20);
/// Longer than the script, so a script that never ends fails instead of hanging.
const MAX_TICKS: usize = 2_000;

fn open(reader: DemoReader, cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let transcript = cx.new(|cx| Transcript::demo_turn(SESSION, reader, cx));
        let approvals = store.read(cx).approvals().clone();
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(HEIGHT)));
    cx.run_until_parked();
    (shown.unwrap(), cx)
}

/// The rows drawn now, by key, with their top and bottom edges.
fn drawn(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> Vec<(String, f32, f32)> {
    let keys: Vec<String> = transcript.read_with(cx, |t, _| t.rows().unwrap().rows().iter().map(|row| row.key.clone()).collect());
    let place = |key: String, cx: &mut VisualTestContext| {
        let selector: &'static str = Box::leak(format!("transcript-row:{key}").into_boxed_str());
        cx.debug_bounds(selector).map(|bounds| (key, f32::from(bounds.top()), f32::from(bounds.bottom())))
    };
    keys.into_iter().filter_map(|key| place(key, cx)).collect()
}

/// Lets `time` pass and draws the frame that was asked for, as a window does: what slides would otherwise stand half
/// way until some later step draws it, and count as a move of that step.
fn tick(time: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(time);
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

/// What one step of the script did to the line being read.
#[derive(Debug)]
struct Moved {
    step: &'static str,
    /// The sum of the moves, and the largest one between two draws.
    total: f32,
    largest: f32,
}

/// Plays the whole script. The line being read is the row in the middle of the view.
fn play(reader: DemoReader, cx: &mut TestAppContext) -> (Vec<Moved>, usize) {
    let (transcript, cx) = open(reader, cx);
    let mut out: Vec<Moved> = Vec::new();
    let (mut before, mut after_last) = (drawn(&transcript, cx), 0);
    for _ in 0..MAX_TICKS {
        tick(TICK, cx);
        let step = transcript.read_with(cx, |t, _| t.demo_step());
        let now = drawn(&transcript, cx);
        if let Some(step) = step {
            if out.last().is_none_or(|last| last.step != step) {
                out.push(Moved { step, total: 0.0, largest: 0.0 });
            }
            let line = before.iter().find(|(_, top, bottom)| (*top..*bottom).contains(&(HEIGHT / 2.0)));
            let moved = line.and_then(|(key, top, _)| now.iter().find(|(held, _, _)| held == key).map(|(_, at, _)| at - top));
            if let Some(last) = out.last_mut() {
                // A line that is not drawn any more left the view: at least by half its height.
                let moved = moved.unwrap_or(-HEIGHT / 2.0);
                last.total += moved;
                last.largest = if moved.abs() > last.largest.abs() { moved } else { last.largest };
            }
        }
        before = now;
        if step == Some("older page") {
            after_last += 1;
            if after_last > 20 {
                break;
            }
        }
    }
    println!("{reader:?}");
    for moved in &out {
        println!("  {:<28} total {:>7.0}  largest {:>6.0}", moved.step, moved.total, moved.largest);
    }
    let rows = transcript.read_with(cx, |t, _| t.rows().unwrap().rows().len());
    (out, rows)
}

/// The steps that moved the line after `from`, where the reader stopped moving by themself.
fn moved_after(from: &str, moves: &[Moved]) -> Vec<&'static str> {
    let start = moves.iter().position(|moved| moved.step == from).unwrap();
    moves[start + 1..].iter().filter(|moved| moved.largest.abs() >= 1.0).map(|moved| moved.step).collect()
}

/// The two pages of twelve rows, and the turn's message, thought, work group and two replies.
const ALL_ROWS: usize = 12 + 12 + 5;

#[gpui::test]
fn the_turn_plays_to_its_end_for_a_reader_at_the_tail(cx: &mut TestAppContext) {
    let (moves, rows) = play(DemoReader::Tail, cx);
    assert_eq!(rows, ALL_ROWS);
    let steps: Vec<_> = moves.iter().map(|moved| moved.step).collect();
    let end = ["reply starts", "reply streams", "turn ends", "words go", "older page"];
    assert!(steps.ends_with(&end), "{steps:?}");
}

#[gpui::test]
fn nothing_in_the_turn_moves_a_reader_who_scrolled_up(cx: &mut TestAppContext) {
    let (moves, rows) = play(DemoReader::Up, cx);
    assert_eq!(rows, ALL_ROWS);
    assert_eq!(moved_after("reader scrolls up", &moves), Vec::<&str>::new());
}

#[gpui::test]
fn nothing_below_the_sent_message_moves_a_reader_parked_at_it(cx: &mut TestAppContext) {
    let (moves, rows) = play(DemoReader::Sent, cx);
    assert_eq!(rows, ALL_ROWS);
    assert_eq!(moved_after("reader at the sent message", &moves), Vec::<&str>::new());
}

#[gpui::test]
fn a_pane_that_grows_to_the_oldest_row_reads_the_older_page(cx: &mut TestAppContext) {
    let (transcript, cx) = open(DemoReader::Tail, cx);
    let len = |cx: &mut VisualTestContext| transcript.read_with(cx, |t, _| t.rows().map_or(0, |rows| rows.rows().len()));
    cx.executor().advance_clock(Duration::from_millis(700));
    cx.run_until_parked();
    assert_eq!(len(cx), 12);
    // Tall enough for every row: the list learns that in its layout. The script's next step is later than what follows.
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(4.0 * HEIGHT)));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert!(len(cx) >= 24, "{}", len(cx));
}

/// The thought closes as the turn goes on: it is rolled up over a few frames, not cut away with its room left empty.
#[gpui::test]
fn a_thought_the_turn_closes_is_rolled_up(cx: &mut TestAppContext) {
    let (_, cx) = open(DemoReader::Tail, cx);
    let (mut shrank, mut last) = (0, 0.0);
    for _ in 0..600 {
        tick(Duration::from_millis(16), cx);
        let now = cx.debug_bounds("unfold-under:thought:thought").map_or(0.0, |bounds| f32::from(bounds.size.height));
        if now > 0.0 && now < last {
            shrank += 1;
        }
        if last > 0.0 && now == 0.0 {
            break;
        }
        last = now;
    }
    assert!(shrank >= 3, "the thought was cut away: it was drawn smaller {shrank} times");
}
