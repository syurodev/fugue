//! Offscreen screenshots of the Settings window for the Linear issue (ADR 0004). Run with
//! `FUGUE_SHOTS_DIR=<dir> cargo run -p fugue-app --features shots`: each scene is drawn in Dark and Light by the real
//! views over sample stores (`fugue-store`'s `shots` module) and written as `settings-<scene>-<theme>.png`. It needs no
//! Screen Recording permission and no visible window, and is not compiled without the feature.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use fugue_module_settings::{BackgroundFailed, BackgroundMode, HostInfo, Pane, SettingsView};
use fugue_store::{settings_scene, SessionStore, SettingsScene};
use gpui::{size, AppContext as _, VisualTestAppContext};
use gpui_component::{Root, ThemeMode};
use ui_kit::px;

/// Where the sample host says its data lives: made up, never a real path.
const SAMPLE_DATA_DIR: &str = "/Users/example/Library/Application Support/Fugue";

struct SampleBackground(Cell<bool>);

impl BackgroundMode for SampleBackground {
    fn is_enabled(&self) -> Result<bool, BackgroundFailed> {
        Ok(self.0.get())
    }

    fn set_enabled(&self, on: bool) -> Result<(), BackgroundFailed> {
        self.0.set(on);
        Ok(())
    }
}

struct Shot {
    name: &'static str,
    scene: SettingsScene,
    pane: Pane,
    raw: bool,
}

const SHOTS: [Shot; 8] = [
    Shot { name: "general", scene: SettingsScene::Ready, pane: Pane::General, raw: false },
    Shot { name: "general-newer-document", scene: SettingsScene::NewerDocument, pane: Pane::General, raw: false },
    Shot { name: "workspaces", scene: SettingsScene::Ready, pane: Pane::Workspaces, raw: false },
    Shot { name: "workspaces-raw", scene: SettingsScene::Ready, pane: Pane::Workspaces, raw: true },
    Shot { name: "workspaces-policy", scene: SettingsScene::PendingPolicy, pane: Pane::Workspaces, raw: false },
    Shot { name: "workspaces-policy-cut", scene: SettingsScene::PendingPolicyCut, pane: Pane::Workspaces, raw: false },
    Shot { name: "workspaces-config-error", scene: SettingsScene::ConfigError, pane: Pane::Workspaces, raw: true },
    Shot { name: "host", scene: SettingsScene::Ready, pane: Pane::Host, raw: false },
];

pub(crate) fn run(dir: PathBuf) {
    if let Err(err) = std::fs::create_dir_all(&dir) {
        eprintln!("could not create {}: {err}", dir.display());
        return;
    }
    let mut cx = VisualTestAppContext::with_asset_source(gpui_platform::current_platform(false), Arc::new(gpui_kit_assets::AllAssets));
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
    });
    for (mode, suffix) in [(ThemeMode::Dark, "dark"), (ThemeMode::Light, "light")] {
        cx.update(|cx| ui_kit::apply(mode, cx));
        for shot in &SHOTS {
            capture(&mut cx, shot, &dir.join(format!("settings-{}-{suffix}.png", shot.name)));
        }
        crate::shots_database_table::run(&mut cx, &dir, suffix);
        crate::shots_detail::run(&mut cx, &dir, suffix);
        crate::shots_images::run(&mut cx, &dir, suffix);
        crate::shots_plan::run(&mut cx, &dir, suffix);
        crate::shots_subagents::run(&mut cx, &dir, suffix);
        crate::shots_tasks::run(&mut cx, &dir, suffix);
    }
}

fn capture(cx: &mut VisualTestAppContext, shot: &Shot, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(680.0), px(560.0)), |window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        settings_scene(&store, shot.scene, cx);
        let host = HostInfo { data_dir: Some(SAMPLE_DATA_DIR.into()), background: Rc::new(SampleBackground(Cell::new(true))) };
        let view = cx.new(|cx| SettingsView::new(store, host, window, cx));
        view.update(cx, |view, cx| {
            view.set_pane(shot.pane, cx);
            if shot.raw {
                view.show_raw_toml(cx);
            }
        });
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
