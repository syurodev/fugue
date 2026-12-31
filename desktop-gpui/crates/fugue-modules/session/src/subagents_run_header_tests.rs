//! What the header over an open run says, and what gives way in a narrow slot.

use std::sync::Arc;

use fugue_store::{SubagentNowBar, SubagentRun, SubagentsStore, TaskControls, Transcript};
use gpui::prelude::*;
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::{screen_px, ControlSize, Tokens, GUTTER};

use super::{badge_of, fit, Badge, Fit, Shown, Tint};
use crate::SubagentsSlotView;

const SESSION: &str = "session";

fn step(warning: bool, label: &str, tooltip: &str) -> Option<SubagentNowBar> {
    Some(SubagentNowBar { warning, label: label.into(), tooltip: tooltip.into(), ..Default::default() })
}

fn run(phase: &str, phase_label: &str, now: Option<SubagentNowBar>) -> SubagentRun {
    SubagentRun { phase: phase.into(), phase_label: phase_label.into(), now, ..Default::default() }
}

#[test]
fn the_badge_says_a_waiting_step_and_else_where_the_run_stands() {
    let badge = |words: &str, tint, said: &str| Some(Badge { words: words.into(), tint, said: said.into() });
    let ask = || step(true, "Waiting for approval", "Waiting for approval npm test\n+1 running");
    assert_eq!(
        badge_of(&run("running", "Running", ask())),
        badge("Waiting for approval", Tint::Waiting, "Waiting for approval npm test\n+1 running")
    );
    // A tooltip that does not name the step is read after its words, and none leaves the words alone.
    let other = run("running", "Running", step(true, "Waiting for approval", "npm test"));
    assert_eq!(badge_of(&other), badge("Waiting for approval", Tint::Waiting, "Waiting for approval. npm test"));
    let bare = run("running", "Running", step(true, "Waiting for approval", ""));
    assert_eq!(badge_of(&bare), badge("Waiting for approval", Tint::Waiting, "Waiting for approval"));
    // A run that is over waits for nothing, whatever its last step says.
    assert_eq!(badge_of(&run("finished", "Done", ask())), badge("Done", Tint::Done, ""));
    // A step that only runs is its row's to say.
    let busy = run("running", "Running", step(false, "Searching", "Searching src"));
    assert_eq!(badge_of(&busy), badge("Running", Tint::Neutral, ""));
    assert_eq!(badge_of(&run("background", "Background", None)), badge("Background", Tint::Neutral, ""));
    assert_eq!(badge_of(&run("failed", "Failed", None)), badge("Failed", Tint::Failed, ""));
    assert_eq!(badge_of(&run("running", "", None)), None);
}

#[gpui::test]
fn each_tint_is_the_tone_of_its_name(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        let t = Tokens::of(cx);
        let tones =
            [(Tint::Waiting, t.tone_warning), (Tint::Done, t.tone_success), (Tint::Failed, t.tone_danger), (Tint::Neutral, t.tone_neutral)];
        for (tint, tone) in tones {
            assert_eq!((tint.tone(t).bg, tint.tone(t).fg), (tone.bg, tone.fg), "{tint:?}");
        }
    });
}

#[test]
fn the_badge_gives_way_before_the_back_buttons_word() {
    let waiting = Some((Tint::Waiting, 140.0));
    let at = |room, badge| fit(room, 150.0, Some(70.0), badge);
    let said = |badge, back_word| Fit { badge, back_word };
    assert_eq!(at(0.0, waiting), said(Shown::Words, true), "not laid out yet");
    assert_eq!(at(400.0, waiting), said(Shown::Words, true));
    // Words as long as there is room to say something, then the icon.
    assert_eq!(at(300.0, waiting), said(Shown::Words, true));
    assert_eq!(at(299.0, waiting), said(Shown::Icon, true));
    // The back button's word goes only when not even the icon fits beside it.
    assert_eq!(at(262.0, waiting), said(Shown::Icon, true));
    assert_eq!(at(261.0, waiting), said(Shown::Words, false));
    assert_eq!(at(170.0, waiting), said(Shown::Icon, false));
    // A phase has no icon to fall back on, and a short one needs no more room than it takes.
    let phase = Some((Tint::Neutral, 50.0));
    assert_eq!(at(286.0, phase), said(Shown::Words, true));
    assert_eq!(at(285.0, phase), said(Shown::Nothing, true));
    assert_eq!(at(227.0, phase), said(Shown::Words, false));
}

fn draw(cx: &mut VisualTestContext) {
    // The header is laid out from the width of the frame before.
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

struct Seen {
    back: Bounds<Pixels>,
    stop: Bounds<Pixels>,
    badge: Option<Bounds<Pixels>>,
    icon: bool,
}

fn seen(now: Option<SubagentNowBar>, phase_label: &str, store: &gpui::Entity<SubagentsStore>, cx: &mut VisualTestContext) -> Seen {
    let mut list = store.read_with(cx, |store, _| store.state().list().clone());
    list.wording.back_label = "Back to subagents".into();
    (list.runs[0].now, list.runs[0].phase_label) = (now, phase_label.into());
    list.runs[0].task_id = "task".into();
    let controls = TaskControls { enabled: true, stop_label: "Stop".into(), ..Default::default() };
    list.wording.stop_label = "Stop".into();
    store.update(cx, |store, cx| store.seed(SESSION, list, false, controls, cx));
    draw(cx);
    Seen {
        back: cx.debug_bounds("subagent-back").unwrap_or_else(|| panic!("no back button")),
        stop: cx.debug_bounds("subagent-stop").unwrap_or_else(|| panic!("no Stop button")),
        badge: cx.debug_bounds("subagent-waiting").or_else(|| cx.debug_bounds("subagent-phase")),
        icon: cx.debug_bounds("subagent-badge-icon").is_some(),
    }
}

#[gpui::test]
fn stop_stays_at_the_end_of_the_header_however_narrow_the_slot(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        store.update(cx, |store, cx| store.seed_detail("demo-sub-1", Default::default(), cx));
        shown = Some(store.clone());
        let approvals = cx.new(|_| fugue_store::ApprovalsStore::new(None));
        Root::new(
            cx.new(|cx| SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, Arc::new(|_, _| {}), |_, _, _| {}, cx)),
            window,
            cx,
        )
    });
    let store = shown.unwrap();
    let ask = step(true, "Waiting for approval", "Waiting for approval npm test");
    let side = screen_px(ControlSize::Compact.height());
    let mut stop_w = None;
    // Wide, three columns of a 1400 px window, and narrower ones.
    for (width, back_word, icon) in [(700.0, true, false), (355.0, true, true), (285.0, false, false), (210.0, false, true)] {
        cx.simulate_resize(gpui::size(screen_px(width), screen_px(400.0)));
        let waits = seen(ask.clone(), "Running", &store, cx);
        let badge = waits.badge.unwrap_or_else(|| panic!("no badge at {width}"));
        assert_eq!(waits.icon, icon, "the badge at {width}");
        // Cut words end inside their badge.
        if let Some(words) = cx.debug_bounds("subagent-badge-words").filter(|_| !icon) {
            assert!(words.right() <= badge.right() && words.left() >= badge.left(), "not cut at {width}: {words:?} {badge:?}");
        }
        assert_eq!(waits.back.size.width > side, back_word, "the back button at {width}: {:?}", waits.back);
        assert!(waits.back.left() >= screen_px(GUTTER), "at {width}");
        assert!(waits.back.right() <= badge.left() && badge.right() <= waits.stop.left(), "they overlap at {width}");
        assert!(waits.stop.right() <= screen_px(width - GUTTER), "Stop left the view at {width}: {:?}", waits.stop);
        assert_eq!(waits.stop.size.width, *stop_w.get_or_insert(waits.stop.size.width), "Stop shrank at {width}");
        // It stays where it is as the wait ends, and with no badge at all.
        for phase_label in ["Running", ""] {
            let goes_on = seen(None, phase_label, &store, cx);
            assert_eq!(goes_on.stop, waits.stop, "Stop jumped at {width} with {phase_label:?}");
        }
    }
    // Narrower than all of it: the back button is cut and Stop is still whole.
    cx.simulate_resize(gpui::size(screen_px(140.0), screen_px(400.0)));
    let least = seen(ask, "Running", &store, cx);
    assert_eq!(Some(least.stop.size.width), stop_w, "Stop shrank");
    assert!(least.stop.right() <= screen_px(140.0 - GUTTER), "Stop left the view: {:?}", least.stop);
}
