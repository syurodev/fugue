//! Offscreen screenshots of FUG-554 transcript images in Dark and Light.
//! Compiled only with `--features shots`.

use std::path::Path;

use fugue_module_session::TranscriptView;
use fugue_store::{images_transcript, ImagesScene, SessionStore};
use gpui::{size, AppContext as _, VisualTestAppContext};
use gpui_component::Root;
use ui_kit::px;

struct ImageShot {
    name: &'static str,
    scene: ImagesScene,
}

const SHOTS: [ImageShot; 3] = [
    ImageShot { name: "local", scene: ImagesScene::Local },
    ImageShot { name: "remote-click-to-load", scene: ImagesScene::RemoteClickToLoad },
    ImageShot { name: "blocked-failed", scene: ImagesScene::BlockedFailed },
];

pub(crate) fn run(cx: &mut VisualTestAppContext, dir: &Path, suffix: &str) {
    for shot in &SHOTS {
        capture(cx, shot, &dir.join(format!("image-{}-{suffix}.png", shot.name)));
    }
}

fn capture(cx: &mut VisualTestAppContext, shot: &ImageShot, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(300.0)), |window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let approvals = store.read(cx).approvals().clone();
        let model = images_transcript(shot.scene, cx);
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
