//! What adding files does to a composer's store (FUG-689): the paths it returns, what it attaches and says, and how
//! long it waits for the file system.

use std::future::Future;
use std::time::Duration;

use fugue_hostlink::{ComposerCommand, SessionComposer, Upload, MAX_CHECK_FILES};
use gpui::{AppContext as _, Entity, ImageFormat, TestAppContext};
use tokio::sync::oneshot;

use crate::attach_model::TOO_MANY;
use crate::attach_read::tests::Scratch;
use crate::attach_read::Picked;
use crate::composer::ComposerStore;
use crate::composer_files::{Added, LOOK_DEADLINE, NOT_LOOKED, STILL_WAITING};
use crate::composer_tests::{host_in, open, open_with};
use crate::dropped_paths::{look, Looked};

fn store(cx: &mut TestAppContext) -> Entity<ComposerStore> {
    cx.new(|_| {
        let mut store = ComposerStore::new(None);
        store.state = open("ready", "");
        store
    })
}

async fn add(store: &Entity<ComposerStore>, picked: Vec<Picked>, cx: &mut TestAppContext) -> Added {
    let added = store.update(cx, |s, cx| s.add_files_to("s1".into(), picked, cx));
    // What is on the way holds the send back.
    store.read_with(cx, |s, _| assert!(s.state.files_block().is_some()));
    added.await
}

/// The files attached and the notice.
fn tray(store: &Entity<ComposerStore>, cx: &mut TestAppContext) -> (usize, Option<String>) {
    store.read_with(cx, |s, _| s.state.tray().map_or((0, None), |t| (t.items().len(), t.notice().map(str::to_owned))))
}

fn names(count: usize, extension: &str) -> Vec<String> {
    (0..count).map(|n| format!("{n}.{extension}")).collect()
}

fn picked(scratch: &Scratch, names: &[String]) -> Vec<Picked> {
    scratch.picked(&names.iter().map(String::as_str).collect::<Vec<_>>())
}

#[gpui::test]
async fn paths_are_chips_that_wait_for_nothing(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let added = add(&store, picked(&scratch, &names(MAX_CHECK_FILES + 8, "txt")), cx).await;
    assert_eq!((added, tray(&store, cx)), (Added::default(), (MAX_CHECK_FILES, Some(TOO_MANY.to_owned()))));
    store.update(cx, |s, _| {
        assert_eq!(s.state.files_block(), None);
        assert!(s.state.check_due().is_none(), "nothing of a reference is asked about");
    });
}

#[gpui::test]
async fn a_mix_stays_in_the_order_given_and_only_the_images_are_asked_about(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let added = store.update(cx, |s, cx| s.add_files_to("s1".into(), scratch.picked(&["a.txt", "b.png", "c.md"]), cx));
    added.await;
    store.read_with(cx, |s, _| {
        let order: Vec<_> = s.state.attached().iter().map(|f| (f.name.as_str(), f.reference.is_some())).collect();
        assert_eq!(order, [("a.txt", true), ("b.png", false), ("c.md", true)]);
    });
}

#[gpui::test]
async fn a_refused_path_is_said_and_the_rest_goes_on(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    add(&store, scratch.picked(&["a @b.txt", "ok.txt"]), cx).await;
    let (files, notice) = tray(&store, cx);
    assert!(files == 1 && notice.unwrap().starts_with("\"a @b.txt\" was not added"));
}

/// A look that answers only after `seconds`, with what is there.
fn slow(picked: Vec<Picked>, seconds: u64, cx: &TestAppContext) -> impl Future<Output = Looked> + Send + 'static {
    let executor = cx.executor();
    async move {
        executor.timer(Duration::from_secs(seconds)).await;
        look(picked)
    }
}

#[gpui::test]
async fn a_look_that_hangs_is_given_up_and_its_late_answer_thrown_away(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let looking = slow(scratch.picked(&["a.png", "b.txt"]), 60, cx);
    let added = store.update(cx, |s, cx| s.add_looked("s1".into(), true, looking, cx));
    cx.executor().advance_clock(LOOK_DEADLINE - Duration::from_secs(1));
    store.read_with(cx, |s, _| assert!(s.state.files_block().is_some()));
    store.update(cx, |s, _| s.state.tray_mut("s1").say("Something else.".to_owned()));
    cx.executor().advance_clock(Duration::from_secs(2));
    store.read_with(cx, |s, _| assert_eq!(s.state.files_block(), None));
    assert_eq!(tray(&store, cx), (0, Some(NOT_LOOKED.to_owned())));
    cx.executor().advance_clock(Duration::from_secs(120));
    assert_eq!(added.await, Added::default());
    assert_eq!(tray(&store, cx), (0, Some(NOT_LOOKED.to_owned())));
}

#[gpui::test]
async fn a_hung_look_keeps_its_slot_past_the_deadline(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let drives: Vec<_> = (0..2)
        .map(|n| {
            let (answer, drive) = oneshot::channel::<()>();
            let looking = async move {
                drive.await.ok();
                Looked::default()
            };
            store.update(cx, |s, cx| s.add_looked(format!("other{n}"), true, looking, cx)).detach();
            answer
        })
        .collect();
    cx.run_until_parked();
    cx.executor().advance_clock(LOOK_DEADLINE + Duration::from_secs(1));
    store.update(cx, |s, _| s.state.tray_mut("s1").say("Something else.".to_owned()));
    let refused = store.update(cx, |s, cx| s.add_files_to("s1".into(), scratch.picked(&["b.txt"]), cx));
    assert_eq!(refused.await, Added::default());
    assert_eq!(tray(&store, cx), (0, Some(STILL_WAITING.to_owned())));

    // Clipboard bytes go to no drive.
    let pasted = vec![Picked::Image { format: ImageFormat::Png, bytes: vec![1] }];
    add(&store, pasted, cx).await;
    assert_eq!(tray(&store, cx), (1, None));

    for answer in drives {
        answer.send(()).unwrap();
    }
    cx.run_until_parked();
    add(&store, scratch.picked(&["c.txt"]), cx).await;
    assert_eq!(tray(&store, cx).0, 2);
}

#[gpui::test]
async fn chips_whose_draft_has_no_tray_any_more_are_counted(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let added = store.update(cx, |s, cx| s.add_files_to("s1".into(), scratch.picked(&["a.png", "b.txt"]), cx));
    store.update(cx, |s, cx| s.drop_files("s1", cx));
    assert_eq!(added.await.lost, 2);
}

/// A composer of session `s1` with `a b.txt` added, on a host that takes references or not.
async fn with_a_file(takes: bool, cx: &mut TestAppContext) -> (Scratch, Entity<ComposerStore>) {
    let (scratch, store) = (Scratch::new(), store(cx));
    store.update(cx, |s, _| s.state = open_with(SessionComposer { takes_file_references: takes, ..host_in("ready", "") }));
    add(&store, scratch.picked(&["a b.txt"]), cx).await;
    (scratch, store)
}

/// The text and files of the Send of `typed`.
fn sent(store: &Entity<ComposerStore>, typed: &str, cx: &mut TestAppContext) -> (String, Vec<Upload>) {
    store.update(cx, |s, _| {
        assert!(s.state.can_submit(typed), "files alone are a message");
        let Some(ComposerCommand::Send { text, files, .. }) = s.state.submit(typed, "c1") else { panic!("no send") };
        (text, files)
    })
}

#[gpui::test]
async fn a_host_that_takes_references_gets_the_path_apart_from_the_text(cx: &mut TestAppContext) {
    for typed in ["read it", ""] {
        let (scratch, store) = with_a_file(true, cx).await;
        let (text, files) = sent(&store, typed, cx);
        let path = scratch.0.join("a b.txt").display().to_string();
        assert_eq!(text, typed);
        assert_eq!(files.iter().filter_map(|f| f.reference.as_ref()).map(|r| r.path.clone()).collect::<Vec<_>>(), [path]);
    }
}

#[gpui::test]
async fn a_host_that_takes_none_gets_the_quoted_path_in_the_text(cx: &mut TestAppContext) {
    for typed in ["read it", ""] {
        let (scratch, store) = with_a_file(false, cx).await;
        let (text, files) = sent(&store, typed, cx);
        let line = format!("'{}'", scratch.0.join("a b.txt").display());
        let want = if typed.is_empty() { line } else { format!("{typed}\n{line}") };
        assert_eq!((text, files.len()), (want, 0));
    }
}

#[gpui::test]
async fn a_reference_moves_to_another_composer_with_its_draft(cx: &mut TestAppContext) {
    let (_scratch, store) = with_a_file(true, cx).await;
    let tray = store.update(cx, |s, _| std::mem::take(s.state.tray_mut("s1")).settled());
    assert_eq!((tray.items().len(), tray.notice()), (1, None));
}
