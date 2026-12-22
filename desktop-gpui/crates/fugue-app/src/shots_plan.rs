//! Offscreen screenshots of FUG-557 plan cards, message origin labels and row chips in Dark and Light.
//! Compiled only with `--features shots`.

use std::path::Path;

use fugue_module_session::TranscriptView;
use fugue_store::{plan_transcript, PlanScene, SessionStore};
use gpui::{size, AppContext as _, VisualTestAppContext};
use gpui_component::Root;
use ui_kit::px;

struct PlanShot {
    name: &'static str,
    scene: PlanScene,
    height: f32,
}

const SHOTS: [PlanShot; 3] = [
    PlanShot { name: "plan-card", scene: PlanScene::PlanCard, height: 240.0 },
    PlanShot { name: "plan-card-locked", scene: PlanScene::PlanCardLocked, height: 140.0 },
    PlanShot { name: "message-origin-chips", scene: PlanScene::MessageOriginChips, height: 220.0 },
];

pub(crate) fn run(cx: &mut VisualTestAppContext, dir: &Path, suffix: &str) {
    for shot in &SHOTS {
        capture(cx, shot, &dir.join(format!("{}-{suffix}.png", shot.name)));
    }
}

fn capture(cx: &mut VisualTestAppContext, shot: &PlanShot, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(shot.height)), |window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let approvals = store.read(cx).approvals().clone();
        let model = plan_transcript(shot.scene, cx);
        let view = cx.new(|cx| TranscriptView::new(model, approvals, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    let Ok(handle) = opened else {
        eprintln!("could not open a window for {}", shot.name);
        return;
    };
    cx.run_until_parked();
    match cx.capture_screenshot(handle.into()) {
        Ok(image) => match image.save(path) {
            Ok(()) => println!("{}", path.display()),
            Err(err) => eprintln!("could not write {}: {err}", path.display()),
        },
        Err(err) => eprintln!("could not capture {}: {err}", shot.name),
    }
    let _ = cx.update_window(handle.into(), |_, window, _| window.remove_window());
}
