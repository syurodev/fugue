//! Offscreen screenshots of FUG-556 task controls, waiting row actions, and notice banners in Dark and Light.
//! Compiled only with `--features shots`.

use std::path::Path;

use fugue_module_session::TranscriptView;
use fugue_store::{tasks_transcript, SessionStore, TasksScene};
use gpui::{size, AppContext as _, VisualTestAppContext};
use gpui_component::Root;
use ui_kit::px;

struct TasksShot {
    name: &'static str,
    scene: TasksScene,
    height: f32,
}

const SHOTS: [TasksShot; 3] = [
    TasksShot { name: "task-controls-running", scene: TasksScene::TaskControlsRunning, height: 180.0 },
    TasksShot { name: "waiting-row-action", scene: TasksScene::WaitingRowAction, height: 180.0 },
    TasksShot { name: "notice-banners", scene: TasksScene::NoticeBanners, height: 280.0 },
];

pub(crate) fn run(cx: &mut VisualTestAppContext, dir: &Path, suffix: &str) {
    for shot in &SHOTS {
        capture(cx, shot, &dir.join(format!("{}-{suffix}.png", shot.name)));
    }
}

fn capture(cx: &mut VisualTestAppContext, shot: &TasksShot, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(shot.height)), |window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let approvals = store.read(cx).approvals().clone();
        let model = tasks_transcript(shot.scene, cx);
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
