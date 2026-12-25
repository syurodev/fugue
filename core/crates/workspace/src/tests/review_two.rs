//! What the second review found: each test fails without its fix.

use std::os::fd::AsFd;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::sync::Arc;

use super::{spec, Fixture, TempDir};
use crate::config::{Patch, PatchValue};
use crate::files::{FileIndex, OpenFileRef, OpenFiles};
use crate::{config, fsys, Kind, Paths, Workspaces};

/// The root `repo` of a fresh workspace gives way to a link to `other`; the file is untouched.
fn swapped(fx: &Fixture) -> (crate::Workspace, std::path::PathBuf) {
    let (repo, ws) = fx.workspace();
    let other = fx.tmp.dir("other");
    std::fs::remove_dir(&repo).unwrap();
    symlink(&other, &repo).unwrap();
    (ws, other)
}

#[test]
fn an_accepted_root_that_became_a_link_waits_and_no_other_change_accepts_it() {
    let fx = Fixture::new();
    let (ws, other) = swapped(&fx);
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();
    let pending = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(pending.pending_confirmation);
    assert!(pending.policy_diff[0].new.contains(&format!("repo -> {}", other.display())));

    let hash = &pending.config_hash;
    let patch = Patch { key: "name".to_owned(), value: Some(PatchValue::String("x".to_owned())) };
    let results = [
        fx.service.patch_config(&fx.db, &ws.id, hash, &[patch]),
        fx.service.update_config(&fx.db, &ws.id, original.as_bytes(), hash),
        fx.service.add_root(&fx.db, &ws.id, hash, &spec("more", &fx.tmp.dir("more"), "ro")),
    ];
    for result in results {
        assert_eq!(result.err().unwrap().kind, Kind::ConfigUnconfirmed);
    }
    assert_eq!(fx.service.set_language_consent(&fx.db, &ws.id, true).err().unwrap().kind, Kind::ConfigUnconfirmed);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    let repaired = fx.service.confirm_config(&fx.db, &ws.id, hash, &pending.policy_diff).unwrap();
    assert!(!repaired.pending_confirmation);
    assert_eq!(repaired.roots[0].path, other.to_str().unwrap());
    assert_eq!(repaired.policy_revision, 2);
}

/// The Go host accepted roots as written, links included.
#[test]
fn an_accepted_copy_with_a_root_spelled_as_a_link_waits() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    symlink(&repo, fx.tmp.path("alias")).unwrap();
    let path = fx.service.paths().config_path(&ws.id);
    let spelled = std::fs::read_to_string(&path).unwrap().replace(repo.to_str().unwrap(), fx.tmp.path("alias").to_str().unwrap());
    std::fs::write(&path, &spelled).unwrap();
    std::fs::write(fx.service.paths().accepted_dir(&ws.id).join("accepted.toml"), &spelled).unwrap();
    let hash = config::hash(spelled.as_bytes());
    fx.db.execute("UPDATE workspaces SET config_hash = ?1, accepted_config_hash = ?1", [&hash]).unwrap();
    assert!(fx.service.get(&fx.db, &ws.id).unwrap().pending_confirmation);
}

#[test]
fn a_link_retargeted_after_it_was_shown_is_not_confirmed() {
    let fx = Fixture::new();
    let (ws, other) = swapped(&fx);
    let pending = fx.service.get(&fx.db, &ws.id).unwrap();
    let repo = fx.tmp.path("repo");
    std::fs::remove_file(&repo).unwrap();
    symlink(fx.tmp.dir("third"), &repo).unwrap();
    let err = fx.service.confirm_config(&fx.db, &ws.id, &pending.config_hash, &pending.policy_diff).err().unwrap();
    assert_eq!(err.kind, Kind::ConfigUnconfirmed);
    let written = std::fs::read_to_string(fx.service.paths().config_path(&ws.id)).unwrap();
    assert!(!written.contains(other.to_str().unwrap()) && !written.contains("/third"));
}

#[test]
fn a_directory_without_its_write_bit_is_still_removed() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let locked = fx.service.paths().scratch_dir(&ws.id).join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("f"), "x").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    fx.service.delete(&fx.db, &ws.id, &ws.config_hash, "w").unwrap();
    assert!(!fx.service.paths().workspace_dir(&ws.id).exists());
}

#[test]
fn workspaces_moved_out_of_the_fugue_home_stay_read_only() {
    let fx = Fixture::new();
    let moved = fx.tmp.dir("moved");
    fx.tmp.file("home/Fugue/config.toml", format!("[host]\nworkspaces_dir = \"{}\"\n", moved.display()));
    let home = fx.tmp.path("home");
    let paths = Paths::resolve(None, &home, &fx.tmp.path("data"), &fx.tmp.path("run")).unwrap();
    let ids = Arc::new(fugue_platform::ids::UuidV7::new(fx.clock.clone(), Arc::new(fugue_platform::ids::OsRandom)));
    let service = Workspaces::new(paths, &home, fx.clock.clone(), ids, Arc::new(|_: &str| {}));
    let ws = service.create(&fx.db, "w", &[spec("all", &fx.tmp.0, "rw")]).unwrap();
    let toml = format!("moved/{}/fugue.toml", ws.id);
    let read = service.read_file(&ws, "", &toml, 0, 0).unwrap();
    let err = service.write_file(&ws, "", &toml, &read.stamp.version, "name = \"x\"\n").err().unwrap();
    assert_eq!(err.kind, Kind::FileReadOnly);
}

#[test]
fn a_blank_around_the_workspaces_directory_is_refused_when_read() {
    let fx = Fixture::new();
    fx.tmp.file("home/Fugue/config.toml", "[host]\nworkspaces_dir = \" /tmp/x\"\n");
    assert_eq!(fx.service.global_config().err().unwrap().kind, Kind::ConfigInvalid);
}

#[test]
fn a_save_that_would_pass_the_limit_is_refused() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    std::fs::write(repo.join("f"), "x\n").unwrap();
    let read = fx.service.read_file(&ws, "", "f", 0, 0).unwrap();
    let full = "a".repeat(1 << 20);
    let err = fx.service.write_file(&ws, "", "f", &read.stamp.version, &full).err().unwrap();
    assert_eq!(err.kind, Kind::FileTooLarge);
    assert_eq!(std::fs::read(repo.join("f")).unwrap(), b"x\n");
}

#[test]
fn a_notified_change_that_keeps_size_and_time_is_reported() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let path = repo.join("f");
    std::fs::write(&path, "aa").unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let file = OpenFileRef { workspace_id: ws.id.clone(), root_name: "repo".to_owned(), path: "f".to_owned() };
    let mut open = OpenFiles::new();
    open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", &[file]).unwrap();
    std::fs::write(&path, "bb").unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    open.mark_dirty(&path, false);
    assert_eq!(open.poll(true).len(), 1);
    open.mark_dirty(&path, false);
    assert!(open.poll(true).is_empty());
}

#[test]
fn a_spent_entry_budget_opens_no_further_directory() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    for name in ["a/1", "a/2", "a/3", "a/4", "b/1"] {
        fx.tmp.file(&format!("repo/{name}"), "x");
    }
    let found = FileIndex::with_max_entries(4).find(&fx.service, &ws, "", 0).unwrap();
    assert!(found.truncated);
    assert!(found.matches.iter().all(|m| m.path.starts_with("a/")), "{}", found.matches.len());
}

#[test]
fn a_directory_is_flushed_through_a_descriptor_that_only_passes() {
    let tmp = TempDir::new();
    let chain = fsys::open_canonical_dir(&tmp.0).unwrap();
    fsys::sync_dir(chain[chain.len() - 1].as_fd()).unwrap();
}

#[test]
fn a_replacement_that_is_refused_leaves_the_file_and_no_other() {
    let tmp = TempDir::new();
    let file = tmp.file("f", "old");
    let dir = fsys::open_dir(&tmp.0).unwrap();
    assert!(!fsys::replace_if(dir.as_fd(), "f".as_ref(), b"new", 0o600, "t", || false).unwrap());
    assert_eq!(std::fs::read(file).unwrap(), b"old");
    assert_eq!(std::fs::read_dir(&tmp.0).unwrap().count(), 1);
}

#[test]
fn an_update_that_drops_the_linked_root_is_taken() {
    let fx = Fixture::new();
    let (ws, _) = swapped(&fx);
    let hash = fx.service.get(&fx.db, &ws.id).unwrap().config_hash;
    let updated = fx.service.update_config(&fx.db, &ws.id, b"name = \"w\"\n", &hash).unwrap();
    assert!(!updated.pending_confirmation && updated.roots.is_empty());
}

#[test]
fn a_directory_of_another_user_is_not_removable() {
    let tmp = TempDir::new();
    tmp.dir("d/inner");
    let dir = fsys::open_dir(&tmp.0).unwrap();
    let own = rustix::process::geteuid().as_raw();
    assert!(fsys::removable_by(dir.as_fd(), "d".as_ref(), 0, own).is_ok());
    assert!(fsys::removable_by(dir.as_fd(), "d".as_ref(), 0, own.wrapping_add(1)).is_err());
}

#[test]
fn a_secret_is_what_the_detector_finds_or_a_private_key_header() {
    assert!(config::contains_secret("-----BEGIN RSA PRIVATE KEY-----"));
    // A longer body is not a Google key, as the detector and Go read it.
    assert!(!config::contains_secret(&format!("AIza{}", "a1".repeat(18))));
}
