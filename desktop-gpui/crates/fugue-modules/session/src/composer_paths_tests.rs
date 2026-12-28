//! Where the paths of added files land (FUG-689): at the cursor as one edit, and nowhere once the composer no longer
//! shows the draft they were meant for.

use std::path::PathBuf;

use fugue_store::{ComposerStore, ComposerTarget, Picked};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::{Root, WindowExt as _};

use crate::composer::Composer;

/// A page and an image in a directory removed at the end of the test.
struct Files(PathBuf);

impl Files {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fugue-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["page.html", "shot.png"] {
            std::fs::write(dir.join(file), b"x").unwrap();
        }
        Self(dir)
    }

    fn page(&self) -> String {
        self.0.join("page.html").display().to_string()
    }

    fn picked(&self) -> Vec<Picked> {
        ["page.html", "shot.png"].map(|f| Picked::Path(self.0.join(f))).into()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A composer on the new session of workspace `w1`.
fn composer(cx: &mut TestAppContext) -> (Entity<ComposerStore>, Entity<Composer>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let store = cx.new(|_| ComposerStore::new(None));
    let mut composer = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Composer::new(store.clone(), None, window, cx));
        composer = Some(view.clone());
        Root::new(view, window, cx)
    });
    show(&store, "w1", cx);
    (store, composer.unwrap(), cx)
}

fn show(store: &Entity<ComposerStore>, workspace: &str, cx: &mut VisualTestContext) {
    store.update(cx, |s, cx| s.want(ComposerTarget::Draft(workspace.into()), cx));
    cx.run_until_parked();
}

fn state(composer: &Entity<Composer>, store: &Entity<ComposerStore>, cx: &mut VisualTestContext) -> (String, usize, usize) {
    let toasts = cx.update(|window, cx| window.notifications(cx).len());
    (composer.read_with(cx, |c, cx| c.text(cx)), store.read_with(cx, |s, _| s.state().attached().len()), toasts)
}

#[gpui::test]
fn paths_replace_the_selection_and_one_undo_takes_them_back(cx: &mut TestAppContext) {
    let files = Files::new("insert");
    let (store, composer, cx) = composer(cx);
    cx.update(|window, cx| {
        composer.update(cx, |c, cx| {
            c.input.update(cx, |input, cx| {
                input.replace("see XX now", window, cx);
                input.set_selected_range(4..6, cx);
            });
            c.add_files(files.picked(), window, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(state(&composer, &store, cx), (format!("see {} now", files.page()), 1, 0));
    cx.dispatch_action(gpui_component::input::Undo);
    cx.run_until_parked();
    assert_eq!(composer.read_with(cx, |c, cx| c.text(cx)), "see XX now");
}

#[gpui::test]
fn a_drop_answered_after_a_switch_keeps_its_chip_and_adds_no_path(cx: &mut TestAppContext) {
    let files = Files::new("switched");
    let (store, composer, cx) = composer(cx);
    cx.update(|window, cx| composer.update(cx, |c, cx| c.add_files(files.picked(), window, cx)));
    // Before the look at the files has run.
    store.update(cx, |s, cx| s.want(ComposerTarget::Draft("w2".into()), cx));
    cx.run_until_parked();
    assert_eq!(state(&composer, &store, cx), (String::new(), 0, 1));
    show(&store, "w1", cx);
    // The image is in the tray of the draft it was dropped on; the path is nowhere.
    assert_eq!(state(&composer, &store, cx), (String::new(), 1, 1));
}

#[gpui::test]
fn a_choice_answered_after_a_switch_adds_nothing(cx: &mut TestAppContext) {
    let files = Files::new("chosen");
    let (store, composer, cx) = composer(cx);
    show(&store, "w2", cx);
    cx.update(|window, cx| composer.update(cx, |c, cx| c.chosen("draft:w1".into(), files.picked(), window, cx)));
    cx.run_until_parked();
    assert_eq!(state(&composer, &store, cx), (String::new(), 0, 1));
    show(&store, "w1", cx);
    assert_eq!(state(&composer, &store, cx), (String::new(), 0, 1));
}

#[gpui::test]
fn a_choice_answered_after_the_view_was_released_adds_nothing(cx: &mut TestAppContext) {
    let files = Files::new("released");
    let (store, composer, cx) = composer(cx);
    composer.update(cx, |c, cx| c.retire(cx));
    cx.update(|window, cx| composer.update(cx, |c, cx| c.chosen("draft:w1".into(), files.picked(), window, cx)));
    cx.run_until_parked();
    assert_eq!(state(&composer, &store, cx), (String::new(), 0, 1));
}
