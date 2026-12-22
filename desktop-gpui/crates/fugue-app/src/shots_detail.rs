//! Offscreen screenshots of FUG-553 transcript tool-row details in Dark and Light.
//! Compiled only with `--features shots`.

use std::path::Path;

use fugue_module_session::TranscriptView;
use fugue_store::{detail_transcript, DetailScene, SessionStore};
use gpui::{size, AppContext as _, VisualTestAppContext};
use gpui_component::Root;
use ui_kit::px;

struct DetailShot {
    name: &'static str,
    scene: DetailScene,
}

const SHOTS: [DetailShot; 6] = [
    DetailShot { name: "diff", scene: DetailScene::Diff },
    DetailShot { name: "terminal", scene: DetailScene::Terminal },
    DetailShot { name: "table", scene: DetailScene::Table },
    DetailShot { name: "jira", scene: DetailScene::Jira },
    DetailShot { name: "mcp-error", scene: DetailScene::McpError },
    DetailShot { name: "cut-failed", scene: DetailScene::CutFailed },
];

pub(crate) fn run(cx: &mut VisualTestAppContext, dir: &Path, suffix: &str) {
    for shot in &SHOTS {
        capture(cx, shot, &dir.join(format!("detail-{}-{suffix}.png", shot.name)));
    }
}

fn capture(cx: &mut VisualTestAppContext, shot: &DetailShot, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(380.0)), |window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let approvals = store.read(cx).approvals().clone();
        let model = detail_transcript(shot.scene, cx);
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
