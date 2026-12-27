use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui::TestAppContext;

use super::*;
use crate::composer::ComposerStore;
use crate::composer_model::Target;

#[derive(Default)]
struct Disk {
    files: Mutex<HashMap<&'static str, Vec<u8>>>,
    writes: Mutex<usize>,
}

impl LibraryStorage for Arc<Disk> {
    fn read(&self, file: LibraryFile) -> Option<Vec<u8>> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner).get(file.name()).cloned()
    }
    fn write(&self, file: LibraryFile, bytes: &[u8]) {
        *self.writes.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.files.lock().unwrap_or_else(PoisonError::into_inner).insert(file.name(), bytes.to_vec());
    }
}

fn writes(disk: &Disk) -> usize {
    *disk.writes.lock().unwrap_or_else(PoisonError::into_inner)
}

#[gpui::test]
fn typing_is_written_once_after_a_pause_and_an_idle_library_writes_nothing(cx: &mut TestAppContext) {
    let disk = Arc::new(Disk::default());
    cx.update(|cx| ComposerLibrary::install(Arc::new(disk.clone()), cx));
    let library = cx.update(ComposerLibrary::global);
    for text in ["h", "he", "hel"] {
        library.update(cx, |l, cx| l.set_draft("s", text, cx));
    }
    assert_eq!(writes(&disk), 0, "not on the UI thread, and not before the pause");
    cx.executor().advance_clock(WRITE_AFTER);
    cx.run_until_parked();
    assert_eq!(writes(&disk), 1);
    cx.executor().advance_clock(WRITE_AFTER * 20);
    cx.run_until_parked();
    assert_eq!(writes(&disk), 1);
}

#[gpui::test]
fn a_session_draft_comes_back_after_a_restart_and_goes_once_sent(cx: &mut TestAppContext) {
    let disk = Arc::new(Disk::default());
    cx.update(|cx| ComposerLibrary::install(Arc::new(disk.clone()), cx));
    let store = cx.new(|_| ComposerStore::new(None));
    store.update(cx, |store, cx| {
        store.want(Target::Session("s".into()), cx);
        store.sync(None, "", cx);
        store.typed("s", "half a thought", cx);
    });
    cx.update(|cx| ComposerLibrary::global(cx).update(cx, |l, _| l.flush()));
    // A new run of the app: the library is read again from the same files.
    cx.update(|cx| ComposerLibrary::install(Arc::new(disk.clone()), cx));
    let again = cx.new(|_| ComposerStore::new(None));
    let restored = again.update(cx, |store, cx| {
        store.want(Target::Session("s".into()), cx);
        store.sync(None, "", cx)
    });
    assert_eq!(restored.as_deref(), Some("half a thought"));
    again.update(cx, |store, cx| {
        assert!(store.submit("half a thought", cx).is_some());
    });
    cx.update(|cx| assert_eq!(ComposerLibrary::global(cx).read(cx).draft("s"), None));
}

#[gpui::test]
fn templates_are_saved_listed_before_the_built_in_ones_and_deleted(cx: &mut TestAppContext) {
    let disk = Arc::new(Disk::default());
    cx.update(|cx| ComposerLibrary::install(Arc::new(disk.clone()), cx));
    let library = cx.update(ComposerLibrary::global);
    library.update(cx, |l, cx| {
        assert!(!l.save_template("t", "   ", cx));
        assert!(l.save_template("mine", "body", cx));
        assert_eq!(l.templates()[0].title, "mine");
        assert_eq!(l.templates().len(), 5);
        let id = l.templates()[0].id.clone();
        l.delete_template(&id, cx);
        assert_eq!(l.templates().len(), 4);
        l.delete_template("builtin-fix-tests", cx);
        assert_eq!(l.templates().len(), 4, "a built-in one stays");
    });
}

#[test]
fn an_older_write_never_replaces_a_newer_one() {
    let disk = Arc::new(Disk::default());
    let written = Written::default();
    write(&disk, &written, Job { file: LibraryFile::Drafts, revision: 2, bytes: b"new".to_vec() });
    write(&disk, &written, Job { file: LibraryFile::Drafts, revision: 1, bytes: b"old".to_vec() });
    assert_eq!(disk.read(LibraryFile::Drafts).as_deref(), Some(&b"new"[..]));
}
