//! The dialog's choice goes to the draft it was asked for, also when the view that asked is gone by then (FUG-689).

use std::path::PathBuf;

use fugue_store::{ComposerStore, ComposerTarget};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;

use crate::composer::Composer;

/// Two empty files, removed at the end of the test.
struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn show(store: &Entity<ComposerStore>, workspace: &str, cx: &mut VisualTestContext) {
    store.update(cx, |s, cx| s.want(ComposerTarget::Draft(workspace.into()), cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_choice_that_answers_after_the_view_that_asked_is_gone_goes_to_the_next_one(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let files = Files(std::env::temp_dir().join(format!("fugue-chosen-{}", std::process::id())));
    std::fs::create_dir_all(&files.0).unwrap();
    let paths = [files.0.join("page.html"), files.0.join("shot.png")];
    paths.iter().for_each(|p| std::fs::write(p, b"x").unwrap());

    let asked = cx.new(|_| ComposerStore::new(None));
    let mut composer = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Composer::new(asked.clone(), None, window, cx));
        composer = Some(view.clone());
        Root::new(view, window, cx)
    });
    let composer = composer.unwrap();
    show(&asked, "w1", cx);
    // The app retires the view of a slot that was switched away, and builds another with its own store on the way back.
    composer.update(cx, |c, cx| c.retire(cx));
    cx.update(|window, cx| composer.update(cx, |c, cx| c.chosen("draft:w1", paths.to_vec(), window, cx)));
    cx.run_until_parked();
    asked.read_with(cx, |s, _| assert!(s.state().attached().is_empty(), "nothing goes to the store left behind"));

    let next = cx.new(|_| ComposerStore::new(None));
    let view = cx.update(|window, cx| cx.new(|cx| Composer::new(next.clone(), None, window, cx)));
    show(&next, "w1", cx);
    view.read_with(cx, |c, cx| assert_eq!(c.text(cx), format!("{} ", paths[0].display())));
    next.read_with(cx, |s, _| assert_eq!(s.state().attached().len(), 1, "the image is attached there"));
}
