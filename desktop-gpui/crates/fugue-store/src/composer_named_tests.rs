//! What adding files does to a composer's store (FUG-689): the paths it returns, what it attaches and says, and how
//! long it waits for the file system.

use std::future::Future;
use std::time::Duration;

use fugue_hostlink::MAX_CHECK_FILES;
use gpui::{AppContext as _, Entity, TestAppContext};

use crate::attach_model::TOO_MANY;
use crate::attach_read::tests::Scratch;
use crate::attach_read::Picked;
use crate::composer::ComposerStore;
use crate::composer_files::{Added, LOOK_DEADLINE, NOT_LOOKED};
use crate::composer_tests::open;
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

#[gpui::test]
async fn paths_alone_come_back_and_attach_nothing(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let count = MAX_CHECK_FILES + 8;
    let names: Vec<String> = (0..count).map(|n| format!("{n}.txt")).collect();
    let named = add(&store, scratch.picked(&names.iter().map(String::as_str).collect::<Vec<_>>()), cx).await.named.unwrap();
    assert_eq!((named.count, named.text.lines().count()), (count, count));
    assert_eq!(tray(&store, cx), (0, None));
    store.read_with(cx, |s, _| assert_eq!(s.state.files_block(), None));
}

#[gpui::test]
async fn a_mix_attaches_the_images_and_paths_do_not_count_against_the_limit(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let names: Vec<String> = (0..10).map(|n| format!("{n}.png")).chain((0..MAX_CHECK_FILES).map(|n| format!("{n}.txt"))).collect();
    let named = add(&store, scratch.picked(&names.iter().map(String::as_str).collect::<Vec<_>>()), cx).await.named.unwrap();
    assert_eq!(named.count, MAX_CHECK_FILES);
    assert_eq!(tray(&store, cx), (10, None));

    let (store, more) = (self::store(cx), Scratch::new());
    let names: Vec<String> = (0..=MAX_CHECK_FILES).map(|n| format!("{n}.png")).collect();
    let none = add(&store, more.picked(&names.iter().map(String::as_str).collect::<Vec<_>>()), cx).await;
    assert_eq!((none, tray(&store, cx)), (Added::default(), (10, Some(TOO_MANY.to_owned()))));
}

#[gpui::test]
async fn a_refused_path_is_said_and_the_rest_goes_on(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let named = add(&store, scratch.picked(&["a @b.txt", "ok.txt"]), cx).await.named.unwrap();
    assert_eq!(named.text, scratch.0.join("ok.txt").display().to_string());
    let (files, notice) = tray(&store, cx);
    assert!(files == 0 && notice.unwrap().starts_with("\"a @b.txt\" was not added"));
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
    let added = store.update(cx, |s, cx| s.add_looked("s1".into(), looking, cx));
    cx.executor().advance_clock(LOOK_DEADLINE - Duration::from_secs(1));
    store.read_with(cx, |s, _| assert!(s.state.files_block().is_some()));
    cx.executor().advance_clock(Duration::from_secs(2));
    store.read_with(cx, |s, _| assert_eq!(s.state.files_block(), None));
    assert_eq!(tray(&store, cx), (0, Some(NOT_LOOKED.to_owned())));
    cx.executor().advance_clock(Duration::from_secs(120));
    assert_eq!(added.await, Added::default());
    assert_eq!(tray(&store, cx), (0, Some(NOT_LOOKED.to_owned())));
}

#[gpui::test]
async fn no_more_lookups_are_started_while_the_earlier_ones_are_out(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let out: Vec<_> = (0..2)
        .map(|n| {
            let looking = slow(scratch.picked(&["a.txt"]), 5, cx);
            store.update(cx, |s, cx| s.add_looked(format!("other{n}"), looking, cx))
        })
        .collect();
    let refused = store.update(cx, |s, cx| s.add_files_to("s1".into(), scratch.picked(&["b.txt"]), cx));
    assert_eq!(refused.await, Added::default());
    assert_eq!(tray(&store, cx), (0, Some(NOT_LOOKED.to_owned())));
    cx.executor().advance_clock(Duration::from_secs(6));
    for added in out {
        assert!(added.await.named.is_some());
    }
    assert!(add(&store, scratch.picked(&["c.txt"]), cx).await.named.is_some());
}

#[gpui::test]
async fn chips_whose_draft_has_no_tray_any_more_are_counted(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let added = store.update(cx, |s, cx| s.add_files_to("s1".into(), scratch.picked(&["a.png", "b.txt"]), cx));
    store.update(cx, |s, cx| s.drop_files("s1", cx));
    let added = added.await;
    assert_eq!((added.lost, added.named.map(|n| n.count)), (1, Some(1)));
}
