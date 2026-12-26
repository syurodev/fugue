//! What of the runtime directory is Fugue's own: never read, whatever root holds it. The rest of
//! it belongs to other programs and follows the rules for Fugue's directories: a root reads it,
//! nothing writes it and no local file is shown from it.

use super::{spec, Fixture};
use crate::files::{FileIndex, OpenFileRef, OpenFiles};
use crate::{Kind, Workspace};

fn denied(kind: Option<Kind>) {
    assert_eq!(kind, Some(Kind::PathDenied));
}

fn named(ws: &Workspace, path: &str) -> OpenFileRef {
    OpenFileRef { workspace_id: ws.id.clone(), root_name: ws.roots[0].name.clone(), path: path.to_owned() }
}

/// Nothing of `dir`, a directory of the root of `ws`, is read, listed, searched or watched.
fn kept(fx: &Fixture, ws: &Workspace, dir: &str) {
    let path = format!("{dir}/secret-socket-token");
    denied(fx.service.read_file(ws, "", &path, 0, 0).err().map(|e| e.kind));
    denied(fx.service.list_dir(ws, "", dir).err().map(|e| e.kind));
    denied(fx.service.hash_file(ws, "", &path).err().map(|e| e.kind));
    denied(fx.service.read_local_file(ws, "", &path, 0, 0).err().map(|e| e.kind));
    denied(fx.service.write_file(ws, "", &path, "0", "y").err().map(|e| e.kind));
    let found = FileIndex::new().find(&fx.service, ws, "secret-socket", 0).unwrap();
    assert!(found.matches.is_empty());
    let mut open = OpenFiles::new();
    let refused = open.set(&fx.service, std::slice::from_ref(ws), "c", "w", &[named(ws, &path)]).err();
    denied(refused.map(|e| e.kind));
}

#[test]
fn fugues_own_part_of_the_runtime_directory_is_not_read_through_a_root_above_it() {
    let fx = Fixture::new();
    fx.tmp.file("run/fugue/secret-socket-token", "hunter2");
    let ws = fx.service.create(&fx.db, "w", &[spec("all", &fx.tmp.0, "ro")]).unwrap();
    kept(&fx, &ws, "run/fugue");
}

#[test]
fn a_directory_the_host_keeps_is_not_read_wherever_it_is() {
    let mut fx = Fixture::new();
    // Where the host has a socket, or the whole runtime directory when Fugue made it for itself.
    fx.service.paths.keep_unread(&fx.tmp.0.join("elsewhere")).unwrap();
    fx.service.paths.keep_unread(&fx.tmp.0.join("run")).unwrap();
    fx.tmp.file("elsewhere/secret-socket-token", "hunter2");
    fx.tmp.file("run/secret-socket-token", "hunter2");
    let ws = fx.service.create(&fx.db, "w", &[spec("all", &fx.tmp.0, "ro")]).unwrap();
    kept(&fx, &ws, "elsewhere");
    kept(&fx, &ws, "run");
}

#[test]
fn a_root_below_the_runtime_directory_is_read_as_any_other() {
    let fx = Fixture::new();
    // As a share that a desktop mounts there.
    let share = fx.tmp.0.join("run/gvfs/share");
    fx.tmp.file("run/gvfs/share/notes", "n");
    let ws = fx.service.create(&fx.db, "w", &[spec("share", &share, "rw")]).unwrap();

    assert_eq!(fx.service.read_file(&ws, "", "notes", 0, 0).unwrap().content, "n");
    assert_eq!(fx.service.list_dir(&ws, "", "").unwrap().len(), 1);
    let found = FileIndex::new().find(&fx.service, &ws, "notes", 0).unwrap();
    assert_eq!(found.matches.len(), 1);
    let mut open = OpenFiles::new();
    assert_eq!(open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", &[named(&ws, "notes")]).unwrap(), 1);
    open.check_all();
    std::fs::write(share.join("notes"), "changed").unwrap();
    let looked = open.due(|_| true).into_iter().map(crate::files::Look::run).collect();
    assert_eq!(open.apply(looked).len(), 1);
    // It is still nothing Fugue writes into, or shows as a local file.
    let version = fx.service.read_file(&ws, "", "notes", 0, 0).unwrap().stamp.version;
    let written = fx.service.write_file(&ws, "", "notes", &version, "y").err().map(|e| e.kind);
    assert_eq!(written, Some(Kind::FileReadOnly));
    denied(fx.service.read_local_file(&ws, "", "notes", 0, 0).err().map(|e| e.kind));
}

#[test]
fn a_directory_of_fugues_made_after_a_file_was_opened_is_not_looked_into() {
    let fx = Fixture::new();
    let ws = fx.service.create(&fx.db, "w", &[spec("all", &fx.tmp.0, "ro")]).unwrap();
    let mut open = OpenFiles::new();
    // Neither the file nor its directory is there yet.
    open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", &[named(&ws, "run/fugue/later")]).unwrap();
    fx.tmp.file("run/fugue/later", "hunter2");
    open.check_all();
    let looked = open.due(|_| true).into_iter().map(crate::files::Look::run).collect();
    assert!(open.apply(looked).is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn no_ignore_file_of_fugues_own_directory_is_opened() {
    use rustix::fs::inotify;

    let fx = Fixture::new();
    let private = fx.tmp.file("run/fugue/.gitignore", "*\n");
    let other = fx.tmp.file("run/other/.gitignore", "skip\n");
    let ws = fx.service.create(&fx.db, "w", &[spec("all", &fx.tmp.0, "ro")]).unwrap();
    // The kernel queues an event as each is opened.
    let opens = |path: &std::path::Path| {
        let queue = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC).unwrap();
        inotify::add_watch(&queue, path, inotify::WatchFlags::OPEN).unwrap();
        queue
    };
    let (private, other) = (opens(&private), opens(&other));
    FileIndex::new().find(&fx.service, &ws, "", 0).unwrap();
    let mut buffer = [0_u8; 256];
    assert!(rustix::io::read(&other, &mut buffer).is_ok());
    assert!(rustix::io::read(&private, &mut buffer).is_err());
}

#[test]
fn a_cached_list_is_not_answered_once_nobody_waits() {
    let fx = Fixture::new();
    fx.tmp.file("repo/kept", "x");
    let ws = fx.service.create(&fx.db, "w", &[spec("repo", &fx.tmp.path("repo"), "ro")]).unwrap();
    let index = FileIndex::new();
    assert_eq!(index.find(&fx.service, &ws, "", 0).unwrap().matches.len(), 1);
    let stop = std::sync::atomic::AtomicBool::new(true);
    assert!(index.find_until(&fx.service, &ws, "", 0, &stop).unwrap().matches.is_empty());
}

#[test]
fn a_change_of_policy_is_told_before_anything_more_is_read() {
    use std::sync::{Arc, Mutex};

    use crate::{Records, Result, Workspace};

    struct Told<'a>(&'a fugue_storage::rusqlite::Connection, Arc<Mutex<Vec<&'static str>>>);
    impl Records for Told<'_> {
        fn run<T: Send + 'static>(
            &self,
            step: impl FnOnce(&fugue_storage::rusqlite::Connection) -> Result<T> + Send + 'static,
        ) -> Result<T> {
            step(self.0)
        }
        fn stored(&self, _: &Workspace, _: &[u8]) {
            self.1.lock().unwrap().push("stored");
        }
    }
    let mut fx = Fixture::new();
    let ws = fx.service.create(&fx.db, "w", &[]).unwrap();
    let told = Arc::new(Mutex::new(Vec::new()));
    let policy = Arc::clone(&told);
    fx.service.policy_changed = Arc::new(move |_| policy.lock().unwrap().push("policy"));
    let wider = "name = \"w\"\n[policy]\nshell_allow = [\"ls *\"]\n";
    fx.service.update_config(&Told(&fx.db, Arc::clone(&told)), &ws.id, wider.as_bytes(), &ws.config_hash).unwrap();
    assert_eq!(*told.lock().unwrap(), ["policy", "stored"]);
}
