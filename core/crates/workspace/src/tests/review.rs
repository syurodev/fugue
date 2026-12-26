//! What a review found: each test fails without its fix.

use std::os::unix::fs::symlink;

use super::{spec, Fixture};
use fugue_shellrules::Risk;

use crate::config::{Patch, PatchValue};
use crate::files::{FileChange, FileIndex, FileStamp, OpenFileRef, OpenFiles};
use crate::{Kind, ShellEval};

fn patch(key: &str, value: PatchValue) -> Patch {
    Patch { key: key.to_owned(), value: Some(value) }
}

/// A workspace with root `repo`, its file, and a second directory with a link to it.
fn linked(fx: &Fixture) -> (crate::Workspace, std::path::PathBuf, String) {
    let (repo, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();
    let other = fx.tmp.dir("other");
    symlink(&other, fx.tmp.path("link")).unwrap();
    let through_link = original.replace(repo.to_str().unwrap(), fx.tmp.path("link").to_str().unwrap());
    (ws, path, through_link)
}

#[test]
fn a_root_written_through_a_link_waits_and_is_confirmed_as_its_target() {
    let fx = Fixture::new();
    let (ws, path, through_link) = linked(&fx);
    std::fs::write(&path, &through_link).unwrap();
    let pending = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(pending.pending_confirmation);
    assert_eq!(pending.roots, ws.roots, "an unconfirmed root applied");
    let other = fx.tmp.path("other");
    assert!(pending.policy_diff[0].new.contains(&format!("link -> {}", other.display())));

    let confirmed = fx.service.confirm_config(&fx.db, &ws.id, &pending.config_hash, &pending.policy_diff).unwrap();
    assert!(!confirmed.pending_confirmation);
    assert_eq!(confirmed.roots[0].path, other.to_str().unwrap());
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(!written.contains("/link"), "{written}");
}

/// The same directory under another name is still not what was written before.
#[test]
fn a_link_to_the_accepted_root_waits_too() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();
    symlink(&repo, fx.tmp.path("alias")).unwrap();
    std::fs::write(&path, original.replace(repo.to_str().unwrap(), fx.tmp.path("alias").to_str().unwrap())).unwrap();
    assert!(fx.service.get(&fx.db, &ws.id).unwrap().pending_confirmation);
}

#[test]
fn a_commit_writes_where_a_link_leads() {
    let fx = Fixture::new();
    let (ws, path, through_link) = linked(&fx);
    let updated = fx.service.update_config(&fx.db, &ws.id, through_link.as_bytes(), &ws.config_hash).unwrap();
    assert_eq!(updated.roots[0].path, fx.tmp.path("other").to_str().unwrap());
    assert!(!std::fs::read_to_string(&path).unwrap().contains("/link"));
}

#[test]
fn an_accepted_root_that_became_a_link_is_not_followed() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let other = fx.tmp.dir("other");
    std::fs::remove_dir(&repo).unwrap();
    symlink(&other, &repo).unwrap();
    let loaded = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(loaded.invalid_roots.contains_key("repo"));
    assert_eq!(loaded.roots[0].path, repo.to_str().unwrap());
    assert!(fx.service.session_cwd(&fx.db, &ws.id, "").is_err());
}

#[test]
fn no_change_is_made_over_a_waiting_edit() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let widened = format!("{}[policy]\nshell_allow = [\"rm\"]\n", std::fs::read_to_string(&path).unwrap());
    std::fs::write(&path, &widened).unwrap();
    let hash = fx.service.get(&fx.db, &ws.id).unwrap().config_hash;
    let extra = fx.tmp.dir("extra");
    let service = &fx.service;
    let results = [
        service.patch_config(&fx.db, &ws.id, &hash, &[patch("name", PatchValue::String("x".to_owned()))]),
        service.add_root(&fx.db, &ws.id, &hash, &spec("extra", &extra, "ro")),
        service.remove_root(&fx.db, &ws.id, &hash, "repo"),
        service.update_root(&fx.db, &ws.id, &hash, "repo", &spec("", &repo, "ro")),
    ];
    for result in results {
        assert_eq!(result.err().unwrap().kind, Kind::ConfigUnconfirmed);
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), widened);
    assert!(service.get(&fx.db, &ws.id).unwrap().pending_confirmation);
}

#[test]
fn a_change_of_the_diff_step_approval_waits() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{original}[teams]\napprove_every_diff_step = true\n")).unwrap();
    let pending = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(pending.pending_confirmation);
    assert_eq!(pending.policy_diff[0].key, "teams.approve_every_diff_step");
}

#[test]
fn an_error_never_carries_a_key_that_is_a_secret_or_unbounded() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();
    let token = format!("ghp_{}", "a1".repeat(18));
    let long = "k".repeat(4000);
    for (table, carried) in [(token.as_str(), None), (long.as_str(), Some(128))] {
        std::fs::write(&path, format!("{original}[{table}]\n")).unwrap();
        let error = fx.service.get(&fx.db, &ws.id).unwrap().config_error.unwrap();
        assert_eq!(error.key.map(|key| key.len()), carried);
    }
}

#[test]
fn a_name_in_the_file_is_bounded_and_has_no_backquote() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();
    for name in ["a`b".to_owned(), "n".repeat(201)] {
        std::fs::write(&path, original.replace("name = 'w'", &format!("name = \"{name}\""))).unwrap();
        assert!(fx.service.get(&fx.db, &ws.id).unwrap().config_error.is_some(), "{name}");
    }
}

#[test]
fn a_tree_that_cannot_be_removed_keeps_the_record() {
    // The walk holds a directory open for every level, past the 256 of macOS. A host raises the
    // limit as it starts; without that, this fails on the limit and not on the depth.
    fugue_platform::nofile::raise().unwrap();
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let mut deep = fx.service.paths().scratch_dir(&ws.id);
    for _ in 0..300 {
        deep.push("d");
    }
    std::fs::create_dir_all(deep).unwrap();
    let err = fx.service.delete(&fx.db, &ws.id, &ws.config_hash, "w").err().unwrap();
    assert_eq!(err.kind, Kind::DeleteFailed);
    assert!(fx.service.get(&fx.db, &ws.id).is_ok());
}

#[test]
fn a_watched_file_that_turns_into_a_link_to_the_data_directory_is_not_read() {
    let fx = Fixture::new();
    fx.tmp.file("data/secret", "hunter2");
    let file = fx.tmp.file("f", "1");
    // A root that holds the data directory: only the look itself keeps it out.
    let ws = fx.service.create(&fx.db, "w", &[spec("all", &fx.tmp.0, "ro")]).unwrap();
    let watched = OpenFileRef { workspace_id: ws.id.clone(), root_name: "all".to_owned(), path: "f".to_owned() };
    let mut open = OpenFiles::new();
    assert_eq!(open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", std::slice::from_ref(&watched)).unwrap(), 1);
    std::fs::remove_file(&file).unwrap();
    symlink(fx.tmp.path("data/secret"), &file).unwrap();
    let changes = open.poll(false);
    assert!(changes[0].deleted && changes[0].stamp.version.is_empty());
}

#[test]
fn debug_output_names_no_path_and_no_target() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    fx.tmp.file("repo/hunter2", "x");
    let entries = fx.service.list_dir(&ws, "", "").unwrap();
    let found = FileIndex::new().find(&fx.service, &ws, "hunter", 0).unwrap();
    let file = OpenFileRef { workspace_id: ws.id, root_name: "repo".to_owned(), path: "hunter2".to_owned() };
    let change = FileChange { file: file.clone(), deleted: false, stamp: FileStamp::default() };
    let eval = ShellEval { ask: true, allowed: false, risk: Risk::Read, rule: None, target: "hunter2".to_owned(), env_tag: String::new() };
    let shown = format!("{entries:?} {found:?} {:?} {file:?} {change:?} {eval:?}", found.matches);
    assert!(!entries.is_empty() && !found.matches.is_empty());
    assert!(!shown.contains("hunter2"), "{shown}");
}
