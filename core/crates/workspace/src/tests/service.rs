use std::os::unix::fs::{symlink, PermissionsExt};

use super::{spec, Fixture};
use crate::config::{Patch, PatchValue};
use crate::Kind;

fn patch(key: &str, value: PatchValue) -> Patch {
    Patch { key: key.to_owned(), value: Some(value) }
}

#[test]
fn create_writes_private_files_and_the_accepted_copy() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    assert_eq!(ws.name, "w");
    assert_eq!((ws.config_revision, ws.policy_revision), (1, 1));
    assert_eq!(ws.config_hash, ws.accepted_config_hash);
    assert_eq!(ws.roots[0].path, repo.to_str().unwrap());
    assert_eq!(ws.created_at, "2027-01-15T08:00:00Z");
    let paths = fx.service.paths();
    for file in [paths.config_path(&ws.id), paths.accepted_dir(&ws.id).join("accepted.toml")] {
        assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let md = std::fs::read_to_string(paths.workspace_dir(&ws.id).join("WORKSPACE.md")).unwrap();
    assert!(md.contains("| repo |"));
    assert_eq!(fx.service.list(&fx.db).unwrap().len(), 1);
    assert_eq!(fx.service.session_cwd(&fx.db, &ws.id, "").unwrap(), repo);
}

#[test]
fn create_refuses_bad_input_before_making_anything() {
    let fx = Fixture::new();
    let repo = fx.tmp.dir("repo");
    let inside = fx.tmp.dir("repo/inside");
    let cases: Vec<(&str, Vec<_>)> = vec![
        ("", vec![]),
        ("a\nb", vec![]),
        ("AKIAIOSFODNN7EXAMPLE", vec![]),
        ("w", vec![spec("Bad Name", &repo, "rw")]),
        ("w", vec![spec("a", &repo, "write")]),
        ("w", vec![spec("a", &fx.tmp.path("gone"), "rw")]),
        ("w", vec![spec("a", std::path::Path::new("/"), "rw")]),
        ("w", vec![spec("a", &fx.tmp.path("data"), "rw")]),
        ("w", vec![spec("a", &repo, "rw"), spec("b", &inside, "rw")]),
    ];
    for (name, roots) in cases {
        assert!(fx.service.create(&fx.db, name, &roots).is_err(), "{name:?}");
    }
    assert!(!fx.tmp.path("home/Fugue/workspaces").exists());
}

#[test]
fn a_root_reached_by_a_link_into_fugue_is_refused() {
    let fx = Fixture::new();
    symlink(fx.tmp.path("data"), fx.tmp.path("alias")).unwrap();
    let err = fx.service.create(&fx.db, "w", &[spec("a", &fx.tmp.path("alias"), "ro")]).err().unwrap();
    assert_eq!(err.kind, Kind::PathDenied);
}

#[test]
fn an_outside_edit_of_policy_waits_and_can_be_confirmed_or_rejected() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();

    std::fs::write(&path, format!("# note\n{original}")).unwrap();
    let benign = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(!benign.pending_confirmation);
    assert_eq!((benign.config_revision, benign.policy_revision), (2, 1));

    let widened = format!("{original}[policy]\nshell_allow = [\"rm\"]\n");
    std::fs::write(&path, &widened).unwrap();
    let pending = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(pending.pending_confirmation);
    assert!(pending.config.policy.shell_allow.is_empty(), "an unconfirmed rule applied");
    assert_eq!(pending.policy_diff[0].key, "policy.shell_allow");
    assert_eq!(fx.service.session_cwd(&fx.db, &ws.id, "").err().unwrap().kind, Kind::ConfigUnconfirmed);
    assert_eq!(fx.service.set_language_consent(&fx.db, &ws.id, true).err().unwrap().kind, Kind::ConfigUnconfirmed);

    let rejected = fx.service.reject_config(&fx.db, &ws.id, &pending.config_hash).unwrap();
    assert!(!rejected.pending_confirmation);
    assert_eq!(rejected.policy_revision, 1);
    assert!(fx.changed.lock().unwrap().is_empty());

    std::fs::write(&path, &widened).unwrap();
    let pending = fx.service.get(&fx.db, &ws.id).unwrap();
    // A rejection of another version than the one on disk writes nothing.
    assert_eq!(fx.service.reject_config(&fx.db, &ws.id, "0000").err().unwrap().kind, Kind::ConfigChanged);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), widened);
    assert_eq!(fx.service.confirm_config(&fx.db, &ws.id, "0000", &[]).err().unwrap().kind, Kind::ConfigChanged);
    let confirmed = fx.service.confirm_config(&fx.db, &ws.id, &pending.config_hash, &pending.policy_diff).unwrap();
    assert_eq!(confirmed.config.policy.shell_allow, ["rm"]);
    assert_eq!(confirmed.policy_revision, 2);
    assert_eq!(*fx.changed.lock().unwrap(), vec![ws.id]);
}

#[test]
fn a_change_of_the_file_after_it_was_shown_is_not_confirmed() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{original}[policy]\nshell_allow = [\"a\"]\n")).unwrap();
    let shown = fx.service.get(&fx.db, &ws.id).unwrap().config_hash;
    std::fs::write(&path, format!("{original}[policy]\nshell_allow = [\"b\"]\n")).unwrap();
    let err = fx.service.confirm_config(&fx.db, &ws.id, &shown, &[]).err().unwrap();
    assert_eq!(err.kind, Kind::ConfigChanged);
}

#[test]
fn a_broken_file_leaves_the_accepted_policy_in_force() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    std::fs::write(fx.service.paths().config_path(&ws.id), "not [ toml").unwrap();
    let broken = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(broken.config_error.is_some());
    assert_eq!(broken.roots.len(), 1);
    fx.service.reject_config(&fx.db, &ws.id, &broken.config_hash).unwrap();
    assert!(fx.service.get(&fx.db, &ws.id).unwrap().config_error.is_none());
}

#[test]
fn a_changed_accepted_copy_is_refused() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let copy = fx.service.paths().accepted_dir(&ws.id).join("accepted.toml");
    std::fs::write(&copy, "name = \"other\"\n").unwrap();
    assert_eq!(fx.service.get(&fx.db, &ws.id).err().unwrap().kind, Kind::ConfigUnconfirmed);
}

#[test]
fn a_config_that_is_a_link_is_refused() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let path = fx.service.paths().config_path(&ws.id);
    let elsewhere = fx.tmp.file("elsewhere.toml", "name = \"x\"\n");
    std::fs::remove_file(&path).unwrap();
    symlink(elsewhere, &path).unwrap();
    assert_eq!(fx.service.get(&fx.db, &ws.id).err().unwrap().kind, Kind::OwnershipInvalid);
}

#[test]
fn patches_and_roots_go_through_the_versioned_write() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let patched = fx
        .service
        .patch_config(&fx.db, &ws.id, &ws.config_hash, &[patch("policy.approval_mode", PatchValue::String("ask".to_owned()))])
        .unwrap();
    assert_eq!(patched.config.policy.approval_mode, "ask");
    assert_eq!(patched.policy_revision, 2);
    let stale = fx.service.remove_root(&fx.db, &ws.id, &ws.config_hash, "repo").err().unwrap();
    assert_eq!(stale.kind, Kind::ConfigChanged);

    let docs = fx.tmp.dir("docs");
    let added = fx.service.add_root(&fx.db, &ws.id, &patched.config_hash, &spec("docs", &docs, "ro")).unwrap();
    assert_eq!(added.roots.len(), 2);
    let update = crate::Root { access: "rw".to_owned(), ..crate::Root::default() };
    let updated = fx.service.update_root(&fx.db, &ws.id, &added.config_hash, "docs", &update).unwrap();
    assert_eq!(updated.roots[1].access, "rw");
    let removed = fx.service.remove_root(&fx.db, &ws.id, &updated.config_hash, "docs").unwrap();
    assert_eq!(removed.roots.len(), 1);
    assert_eq!(removed.policy_revision, 5);
}

#[test]
fn delete_needs_the_name_and_never_follows_a_link() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let kept = fx.tmp.file("outside/kept", "x");
    symlink(fx.tmp.path("outside"), fx.service.paths().scratch_dir(&ws.id).join("link")).unwrap();
    std::fs::write(repo.join("file"), "y").unwrap();

    let err = fx.service.delete(&fx.db, &ws.id, &ws.config_hash, "other").err().unwrap();
    assert_eq!(err.kind, Kind::ConfirmationRequired);
    let err = fx.service.delete(&fx.db, "../x", &ws.config_hash, "w").err().unwrap();
    assert_eq!(err.kind, Kind::IdInvalid);
    fx.service.delete(&fx.db, &ws.id, &ws.config_hash, "w").unwrap();
    assert!(!fx.service.paths().workspace_dir(&ws.id).exists());
    assert!(!fx.service.paths().accepted_dir(&ws.id).exists());
    assert!(kept.exists() && repo.join("file").exists());
    assert_eq!(fx.service.get(&fx.db, &ws.id).err().unwrap().kind, Kind::NotFound);
}

#[test]
fn delete_keeps_the_record_when_a_directory_is_a_link() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let dir = fx.service.paths().accepted_dir(&ws.id);
    let moved = fx.tmp.path("moved");
    std::fs::rename(&dir, &moved).unwrap();
    symlink(&moved, &dir).unwrap();
    let err = fx.service.delete(&fx.db, &ws.id, &ws.config_hash, "w").err().unwrap();
    assert_eq!(err.kind, Kind::PathDenied);
    assert!(moved.join("accepted.toml").exists());
    assert_eq!(fx.service.list(&fx.db).err().map(|e| e.kind), Some(Kind::ConfigUnconfirmed));
}

#[test]
fn a_root_that_vanishes_is_reported_and_one_that_moves_under_fugue_is_unusable() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    std::fs::remove_dir(&repo).unwrap();
    let missing = fx.service.get(&fx.db, &ws.id).unwrap();
    assert_eq!(missing.missing_roots, ["repo"]);
    assert_eq!(fx.service.read_file(&missing, "", "a", 0, 0).err().unwrap().kind, Kind::RootMissing);

    symlink(fx.tmp.path("data"), &repo).unwrap();
    let hostile = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(hostile.invalid_roots.contains_key("repo"));
    assert!(fx.service.read_file(&hostile, "", "a", 0, 0).is_err());
}

#[test]
fn errors_carry_no_path() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let err = fx.service.read_file(&ws, "", "secret-name", 0, 0).err().unwrap();
    let text = format!("{err} {err:?}");
    assert!(!text.contains("secret-name") && !text.contains(fx.tmp.0.to_str().unwrap()));
}
