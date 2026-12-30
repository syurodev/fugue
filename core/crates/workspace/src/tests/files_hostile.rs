//! Files that are not what a path suggests.

#![allow(clippy::disallowed_methods)]

use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;

use super::Fixture;
use crate::Kind;

#[test]
fn nothing_leaves_the_root() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    fx.tmp.file("outside/secret", "secret");
    fx.tmp.file("repo/dir/file", "inside");
    fx.tmp.file("repo-evil/secret", "secret");
    symlink(fx.tmp.path("outside"), repo.join("abs")).unwrap();
    symlink("../outside/secret", repo.join("rel")).unwrap();
    symlink(fx.tmp.path("repo-evil"), repo.join("prefix")).unwrap();
    // Out and back in: refused, though it ends inside.
    symlink("../repo/dir/file", repo.join("bounce")).unwrap();
    symlink("/", repo.join("slash")).unwrap();
    symlink("abs", repo.join("chain")).unwrap();
    symlink(repo.join("dir/file"), repo.join("inner")).unwrap();
    symlink("dir", repo.join("dirlink")).unwrap();
    for path in [
        "../outside/secret",
        "dir/../../outside/secret",
        "/etc/passwd",
        "abs/secret",
        "rel",
        "prefix/secret",
        "bounce",
        "slash/etc/passwd",
        "chain/secret",
        "",
        "a\0b",
    ] {
        let err = fx.service.read_file(&ws, "", path, 0, 0).err().unwrap();
        assert_eq!(err.kind, Kind::PathOutsideRoot, "{path:?}");
        assert!(fx.service.hash_file(&ws, "", path).is_err(), "{path:?}");
        assert!(fx.service.write_file(&ws, "", path, "x", "y").is_err(), "{path:?}");
        if !path.is_empty() {
            assert!(fx.service.list_dir(&ws, "", path).is_err(), "{path:?}");
        }
    }
    for path in ["inner", "dirlink/file", "./dir//file", "dir/x/../file"] {
        assert_eq!(fx.service.read_file(&ws, "", path, 0, 0).unwrap().content, "inside");
    }
}

/// A file that is gone is looked up by the name it would have, under the same confinement.
#[test]
fn a_file_that_is_gone_is_named_inside_its_root_only() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    fx.tmp.file("outside/secret", "secret");
    fx.tmp.file("repo/dir/file", "inside");
    symlink(fx.tmp.path("outside"), repo.join("abs")).unwrap();
    symlink("../outside/none", repo.join("dangling-out")).unwrap();
    symlink("none/../../outside/secret", repo.join("through-none")).unwrap();
    symlink("/", repo.join("slash")).unwrap();
    symlink("dir", repo.join("dirlink")).unwrap();
    symlink("dir/none", repo.join("dangling-in")).unwrap();
    for path in ["../outside/none", "/etc/none", "abs/none", "abs/deep/none", "dangling-out", "slash/none", "", "a\0b"] {
        let err = fx.service.resolve_path_or_gone(&ws, "", path).err().unwrap();
        assert_eq!(err.kind, Kind::PathOutsideRoot, "{path:?}");
    }
    // Past a part that is not there nothing can be followed.
    for path in ["through-none", "dir/file/none"] {
        assert!(fx.service.resolve_path_or_gone(&ws, "", path).is_err(), "{path:?}");
    }
    let real = std::fs::canonicalize(&repo).unwrap();
    for (path, named) in [
        ("none", "none"),
        ("gone/with/its/folder", "gone/with/its/folder"),
        ("dirlink/none", "dir/none"),
        ("dangling-in", "dir/none"),
        ("dir/file", "dir/file"),
    ] {
        assert_eq!(fx.service.resolve_path_or_gone(&ws, "", path).unwrap(), real.join(named), "{path:?}");
    }
    assert_eq!(fx.service.resolve_path(&ws, "", "none").err().unwrap().kind, Kind::FileNotFound);
}

#[test]
fn a_loop_a_fifo_a_socket_and_a_directory_are_not_files() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    symlink("b", repo.join("a")).unwrap();
    symlink("a", repo.join("b")).unwrap();
    let made = std::process::Command::new("mkfifo").arg(repo.join("fifo")).status().unwrap();
    assert!(made.success());
    let _socket = UnixListener::bind(repo.join("sock")).unwrap();
    std::fs::create_dir(repo.join("dir")).unwrap();
    symlink("/dev/zero", repo.join("zero")).unwrap();
    for path in ["a", "fifo", "sock", "dir", "zero", "fifo/x", "dir/none", "."] {
        assert!(fx.service.read_file(&ws, "", path, 0, 0).is_err(), "{path}");
        assert!(fx.service.hash_file(&ws, "", path).is_err(), "{path}");
        assert!(fx.service.write_file(&ws, "", path, "x", "y").is_err(), "{path}");
        assert!(fx.service.read_local_image(&ws, "", path).is_err(), "{path}");
    }
    for path in ["fifo", "sock", "a", "zero"] {
        let local = repo.join(path);
        let local = local.to_str().unwrap();
        assert!(fx.service.read_local_file(&ws, "", local, 0, 0).is_err(), "{path}");
        // A look reads nothing, so only the kind of the file refuses it.
        assert!(fx.service.look_local_file(&ws, "", local).is_err(), "{path}");
    }
}

#[test]
fn a_locked_file_does_not_stop_the_others_from_being_watched() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    std::fs::create_dir(repo.join("locked")).unwrap();
    std::fs::write(repo.join("locked/a.md"), "x").unwrap();
    std::fs::write(repo.join("good.md"), "x").unwrap();
    let mode = |mode| std::fs::set_permissions(repo.join("locked"), std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0);
    let named = |path: &str| crate::files::OpenFileRef { workspace_id: ws.id.clone(), root_name: String::new(), path: path.to_owned() };
    let mut open = crate::files::OpenFiles::new();
    let watched = open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", &[named("locked/a.md"), named("good.md")]);
    mode(0o755);
    // A superuser watches both.
    assert!(matches!(watched, Ok(1 | 2)));
}

#[test]
fn a_fifo_gitignore_does_not_block() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let made = std::process::Command::new("mkfifo").arg(repo.join(".gitignore")).status().unwrap();
    assert!(made.success());
    assert_eq!(fx.service.list_dir(&ws, "", "").unwrap().len(), 1);
    crate::files::FileIndex::new().find(&fx.service, &ws, "", 0).unwrap();
}

#[test]
fn a_hard_link_is_replaced_and_its_other_name_kept() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let outside = fx.tmp.file("outside", "old");
    std::fs::hard_link(&outside, repo.join("linked")).unwrap();
    let read = fx.service.read_file(&ws, "", "linked", 0, 0).unwrap();
    fx.service.write_file(&ws, "", "linked", &read.stamp.version, "new").unwrap();
    assert_eq!(std::fs::read_to_string(outside).unwrap(), "old");
}

#[test]
fn a_root_below_a_directory_that_cannot_be_listed_still_works() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let closed = fx.tmp.dir("closed");
    let repo = fx.tmp.dir("closed/repo");
    fx.tmp.file("closed/repo/sub/file", "x");
    let mode = |mode| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o100);
    let ws = fx.service.create(&fx.db, "w", &[super::spec("repo", &repo, "rw")]);
    let read = ws.as_ref().map(|ws| fx.service.read_file(ws, "", "sub/file", 0, 0).map(|r| r.content));
    let found = ws.as_ref().map(|ws| crate::files::FileIndex::new().find(&fx.service, ws, "", 0).map(|f| f.matches.len()));
    mode(0o700);
    assert_eq!(read.unwrap().unwrap(), "x");
    assert_eq!(found.unwrap().unwrap(), 1);
}
