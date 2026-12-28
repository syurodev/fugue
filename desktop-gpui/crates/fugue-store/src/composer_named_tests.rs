//! What adding files does to a composer's store (FUG-689): the paths it returns, what it attaches and says, and when
//! the files waiting for a draft are dropped.

use std::path::PathBuf;

use fugue_hostlink::{ComposerUpdate, Update, VaultStatus, VaultUpdate, Write, MAX_CHECK_FILES};
use gpui::{AppContext as _, Entity, TestAppContext, WindowId};

use crate::attach_model::TOO_MANY;
use crate::attach_read::Picked;
use crate::composer::ComposerStore;
use crate::composer_library::ComposerLibrary;
use crate::composer_tests::open;
use crate::dropped_paths::tests::Scratch;
use crate::dropped_paths::Named;
use crate::store::SessionStore;

fn store(cx: &mut TestAppContext) -> Entity<ComposerStore> {
    cx.new(|_| {
        let mut store = ComposerStore::new(None);
        store.state = open("ready", "");
        store
    })
}

async fn add(store: &Entity<ComposerStore>, picked: Vec<Picked>, cx: &mut TestAppContext) -> Option<Named> {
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
    let named = add(&store, scratch.picked(&names.iter().map(String::as_str).collect::<Vec<_>>()), cx).await.unwrap();
    assert_eq!((named.paths.len(), named.text.lines().count()), (count, count));
    assert_eq!(tray(&store, cx), (0, None));
    store.read_with(cx, |s, _| assert_eq!(s.state.files_block(), None));
}

#[gpui::test]
async fn a_mix_attaches_the_images_and_paths_do_not_count_against_the_limit(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let names: Vec<String> = (0..10).map(|n| format!("{n}.png")).chain((0..MAX_CHECK_FILES).map(|n| format!("{n}.txt"))).collect();
    let named = add(&store, scratch.picked(&names.iter().map(String::as_str).collect::<Vec<_>>()), cx).await.unwrap();
    assert_eq!(named.paths.len(), MAX_CHECK_FILES);
    assert_eq!(tray(&store, cx), (10, None));

    let (store, more) = (self::store(cx), Scratch::new());
    let names: Vec<String> = (0..=MAX_CHECK_FILES).map(|n| format!("{n}.png")).collect();
    let none = add(&store, more.picked(&names.iter().map(String::as_str).collect::<Vec<_>>()), cx).await;
    assert_eq!((none, tray(&store, cx)), (None, (10, Some(TOO_MANY.to_owned()))));
}

#[gpui::test]
async fn a_refused_path_is_said_and_the_rest_goes_on(cx: &mut TestAppContext) {
    let (scratch, store) = (Scratch::new(), store(cx));
    let named = add(&store, scratch.picked(&["a @b.txt", "ok.txt"]), cx).await.unwrap();
    assert_eq!(named.paths, [scratch.0.join("ok.txt")]);
    let (files, notice) = tray(&store, cx);
    assert!(files == 0 && notice.unwrap().starts_with("\"a @b.txt\" was not added"));
}

fn hold(key: &str, cx: &mut TestAppContext) {
    let library = cx.update(ComposerLibrary::global);
    library.update(cx, |l, cx| l.hold_late_paths(key, WindowId::from(1), vec![PathBuf::from("/a")], cx));
}

fn waiting(key: &str, cx: &mut TestAppContext) -> bool {
    let library = cx.update(ComposerLibrary::global);
    library.update(cx, |l, _| l.take_late_paths(key, WindowId::from(1), &[WindowId::from(1)])).is_some()
}

#[gpui::test]
fn files_waiting_for_a_draft_go_when_it_is_sent_or_closed(cx: &mut TestAppContext) {
    let written = |op| ComposerUpdate::Written { op, session_id: "s1".into(), result: Ok(()) };
    let sent = store(cx);
    sent.update(cx, |s, _| s.state.submit("hello", "id").is_some());
    hold("s1", cx);
    hold("s2", cx);
    sent.update(cx, |s, cx| s.apply(written(Write::Send), cx));
    assert!(!waiting("s1", cx), "sent");
    assert!(waiting("s2", cx), "another draft keeps its own");

    let closed = store(cx);
    hold("s1", cx);
    closed.update(cx, |s, cx| s.apply(written(Write::Close), cx));
    assert!(!waiting("s1", cx), "closed");
}

#[gpui::test]
fn a_vault_lock_drops_what_waits(cx: &mut TestAppContext) {
    let sessions = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
    hold("s1", cx);
    let status = VaultStatus { state: "locked".into(), ..Default::default() };
    sessions.update(cx, |s, cx| s.apply(Update::Vault(VaultUpdate::Status { seq: 1, result: Ok(status) }), cx));
    assert!(!waiting("s1", cx));
}
