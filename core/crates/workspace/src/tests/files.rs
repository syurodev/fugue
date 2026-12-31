use std::os::unix::fs::PermissionsExt;

use super::{spec, Fixture};
use crate::files::{open_action, FileIndex, LineEnding, LocalContent, OpenAction, OpenFileRef, OpenFiles, ReadOnly};
use crate::Kind;

#[test]
fn a_save_keeps_the_shape_of_the_file_and_needs_its_version() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let file = repo.join("a.txt");
    std::fs::write(&file, "\u{feff}one\r\ntwo\r\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    let read = fx.service.read_file(&ws, "", "a.txt", 0, 0).unwrap();
    assert_eq!((read.content.as_str(), read.total_lines), ("one\ntwo", 2));
    assert_eq!((read.format.line_ending, read.format.bom, read.format.final_newline), (LineEnding::Crlf, true, true));

    let stamp = fx.service.write_file(&ws, "", "a.txt", &read.stamp.version, "one\nthree").unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "\u{feff}one\r\nthree\r\n");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o640);
    assert_eq!(fx.service.hash_file(&ws, "", "a.txt").unwrap(), stamp.version);

    let err = fx.service.write_file(&ws, "", "a.txt", &read.stamp.version, "lost").err().unwrap();
    assert_eq!((err.kind, err.version), (Kind::FileChanged, Some(stamp.version)));
    assert_eq!(std::fs::read_dir(&repo).unwrap().count(), 1, "a temporary file stayed");
}

#[test]
fn reads_are_bounded_and_text_only() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    std::fs::write(repo.join("big"), "é".repeat(600_000)).unwrap();
    std::fs::write(repo.join("bin"), b"a\0b").unwrap();
    std::fs::write(repo.join("lines"), "1\n2\n3\n").unwrap();
    let big = fx.service.read_file(&ws, "", "big", 0, 0).unwrap();
    assert!(big.truncated && big.content.len() <= 1 << 20 && big.stamp.version.is_empty());
    assert_eq!(big.read_only, Some(ReadOnly::TooLarge));
    assert_eq!(fx.service.read_file(&ws, "", "bin", 0, 0).err().unwrap().kind, Kind::NotText);
    let middle = fx.service.read_file(&ws, "", "lines", 2, 2).unwrap();
    assert_eq!((middle.content.as_str(), middle.truncated, middle.total_lines), ("2", true, 3));
    let err = fx.service.write_file(&ws, "", "lines", "x", &"a".repeat((1 << 20) + 1)).err().unwrap();
    assert_eq!(err.kind, Kind::FileTooLarge);
    let huge = std::fs::File::create(repo.join("huge")).unwrap();
    huge.set_len((64 << 20) + 1).unwrap();
    assert_eq!(fx.service.hash_file(&ws, "", "huge").err().unwrap().kind, Kind::FileTooLarge);
}

#[test]
fn read_only_roots_and_protected_paths_are_not_written() {
    let fx = Fixture::new();
    let repo = fx.tmp.dir("repo");
    let ro = fx.tmp.dir("ro");
    fx.tmp.file("repo/.git/config", "x");
    fx.tmp.file("repo/sub/.GIT/config", "x");
    fx.tmp.file("ro/file", "x");
    std::os::unix::fs::symlink(".git/config", repo.join("alias")).unwrap();
    let ws = fx.service.create(&fx.db, "w", &[spec("repo", &repo, "rw"), spec("ro", &ro, "ro")]).unwrap();
    for (root, path, reason) in [
        ("repo", ".git/config", ReadOnly::Protected),
        ("repo", "sub/.GIT/config", ReadOnly::Protected),
        ("repo", "alias", ReadOnly::Protected),
        ("ro", "file", ReadOnly::Root),
    ] {
        let read = fx.service.read_file(&ws, root, path, 0, 0).unwrap();
        assert_eq!(read.read_only, Some(reason), "{path}");
        let err = fx.service.write_file(&ws, root, path, &read.stamp.version, "y").err().unwrap();
        assert_eq!(err.kind, Kind::FileReadOnly, "{path}");
    }
}

#[test]
fn a_root_holding_the_credential_and_fugue_directories_protects_them() {
    let fx = Fixture::new();
    fx.tmp.file("home/.ssh/key", "x");
    fx.tmp.file("data/secret", "x");
    let all = fx.tmp.0.clone();
    // A root may hold the Fugue directories; only a root inside one is refused.
    let ws = fx.service.create(&fx.db, "w", &[spec("all", &all, "rw")]).unwrap();
    let key = fx.service.read_file(&ws, "", "home/.ssh/key", 0, 0).unwrap();
    assert_eq!(key.read_only, Some(ReadOnly::Protected));
    let toml = format!("home/Fugue/workspaces/{}/fugue.toml", ws.id);
    assert_eq!(fx.service.read_file(&ws, "", &toml, 0, 0).unwrap().read_only, Some(ReadOnly::Protected));
    assert_eq!(fx.service.read_file(&ws, "", "data/secret", 0, 0).err().unwrap().kind, Kind::PathDenied);
    assert_eq!(fx.service.list_dir(&ws, "", "data").err().unwrap().kind, Kind::PathDenied);
}

#[test]
fn a_listing_is_sorted_and_marks_what_is_ignored() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    fx.tmp.file("repo/.gitignore", "*.log\nout/\n");
    fx.tmp.file("repo/a.log", "x");
    fx.tmp.file("repo/b.txt", "xx");
    fx.tmp.file("repo/out/c", "x");
    let names: Vec<_> = fx.service.list_dir(&ws, "", "").unwrap().into_iter().map(|e| (e.name, e.is_dir, e.ignored)).collect();
    assert_eq!(
        names,
        [(".gitignore", false, false), ("a.log", false, true), ("b.txt", false, false), ("out", true, true)].map(|(n, d, i)| (
            n.to_owned(),
            d,
            i
        ))
    );
    assert!(fx.service.list_dir(&ws, "", "out").unwrap()[0].ignored);
}

#[test]
fn find_ranks_and_skips_ignored_files_and_links() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    fx.tmp.file("repo/.gitignore", "skip/\n");
    fx.tmp.file("repo/internal/server/main.go", "x");
    fx.tmp.file("repo/main.go", "x");
    fx.tmp.file("repo/skip/main.go", "x");
    fx.tmp.file("outside/main.go", "x");
    std::os::unix::fs::symlink(fx.tmp.path("outside"), repo.join("link")).unwrap();
    let index = FileIndex::new();
    let found = index.find(&fx.service, &ws, "main", 0).unwrap();
    let paths: Vec<_> = found.matches.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, ["main.go", "internal/server/main.go"]);

    fx.tmp.file("repo/main2.go", "x");
    assert_eq!(index.find(&fx.service, &ws, "main", 0).unwrap().matches.len(), 2, "cached");
    fx.clock.advance(std::time::Duration::from_secs(31));
    assert_eq!(index.find(&fx.service, &ws, "main", 0).unwrap().matches.len(), 3);
    fx.tmp.file("repo/main3.go", "x");
    index.invalidate(&repo);
    assert_eq!(index.find(&fx.service, &ws, "main", 0).unwrap().matches.len(), 4);
    let small = FileIndex::with_max_files(1).find(&fx.service, &ws, "", 0).unwrap();
    assert!(small.truncated && small.matches.len() == 1);
}

#[test]
fn a_list_walked_while_its_directory_changed_is_not_kept() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    fx.tmp.file("repo/a", "x");
    // The host reports a change of the root right as each walk of it ends.
    let index = FileIndex::with_walked(|index, root| index.invalidate(root.as_ref()));
    assert_eq!(index.find(&fx.service, &ws, "", 0).unwrap().matches.len(), 1);
    fx.tmp.file("repo/b", "x");
    assert_eq!(index.find(&fx.service, &ws, "", 0).unwrap().matches.len(), 2);
}

#[test]
fn a_local_file_may_be_anywhere_but_in_fugue() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let note = fx.tmp.file("home/notes/a.md", "a\nb\n");
    fx.tmp.file("data/secret", "x");
    let read = fx.service.read_local_file(&ws, "", "~/notes/a.md", 0, 0).unwrap();
    assert_eq!(read.resolved_path, note.to_str().unwrap());
    assert!(matches!(read.content, LocalContent::Text { total_lines: 2, .. }));
    let dir = fx.service.read_local_file(&ws, "", "~/notes", 0, 0).unwrap();
    assert!(matches!(dir.content, LocalContent::Directory));
    for path in [fx.tmp.path("data/secret"), fx.service.paths().config_path(&ws.id), fx.tmp.path("data")] {
        let err = fx.service.read_local_file(&ws, "", path.to_str().unwrap(), 0, 0).err().unwrap();
        assert_eq!(err.kind, Kind::PathDenied);
    }
    std::os::unix::fs::symlink(fx.tmp.path("data/secret"), fx.tmp.path("home/alias")).unwrap();
    assert_eq!(fx.service.read_local_file(&ws, "", "~/alias", 0, 0).err().unwrap().kind, Kind::PathDenied);
    assert_eq!(fx.service.read_local_file(&ws, "", "~/notes/../a", 0, 0).err().unwrap().kind, Kind::PathOutsideRoot);
}

#[test]
fn a_root_itself_is_in_that_root() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    for (root, path) in [("", repo.to_str().unwrap()), ("repo", ".")] {
        let read = fx.service.look_local_file(&ws, root, path).unwrap();
        assert_eq!((read.root_name.as_str(), read.root_relative_path.as_str()), ("repo", ""), "{path}");
    }
}

#[test]
fn only_a_harmless_file_is_opened_with_its_application() {
    let at = |path: &str, directory, mode| open_action(std::path::Path::new(path), directory, mode);
    for harmless in ["/a/b.md", "/a/B.PDF", "/a/c.rs", "/a/d.json"] {
        assert_eq!(at(harmless, false, 0o100_644), OpenAction::Open, "{harmless}");
    }
    for runnable in ["/a/b.sh", "/a/b.desktop", "/a/b.html", "/a/b.svg", "/a/b.exe", "/a/Makefile", "/a/.md", "/a/b.md.run"] {
        assert_eq!(at(runnable, false, 0o100_644), OpenAction::Reveal, "{runnable}");
    }
    for bit in [0o100, 0o010, 0o001] {
        assert_eq!(at("/a/b.md", false, 0o100_644 | bit), OpenAction::Reveal, "an execute bit");
    }
    assert_eq!(at("/a/docs", true, 0o040_755), OpenAction::Open, "a folder is not run");
    for bundle in [
        "/a/X.app",
        "/a/x.Bundle",
        "/a/x.workflow",
        "/a/x.action",
        "/a/x.prefPane",
        "/a/x.saver",
        "/a/x.pkg",
        "/a/x.mpkg",
        "/a/x.plugin",
        "/a/.app",
        "/a/.Bundle",
        "/a/.workflow",
        "/a/.action",
    ] {
        assert_eq!(at(bundle, true, 0o040_755), OpenAction::Reveal, "{bundle}");
    }
}

#[test]
fn the_open_rule_is_applied_to_where_a_link_leads() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let script = fx.tmp.file("home/run.sh", "#!/bin/sh\n");
    std::os::unix::fs::symlink(&script, fx.tmp.path("home/notes.md")).unwrap();
    let read = fx.service.read_local_file(&ws, "", "~/notes.md", 0, 0).unwrap();
    assert_eq!(read.open_action, OpenAction::Reveal);
}

#[test]
fn a_file_the_caller_already_has_is_not_read_again() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let note = fx.tmp.file("home/a.md", "one");
    let read = |lines, known: Option<&str>| fx.service.read_local_file_since(&ws, "", "~/a.md", lines, known).unwrap();
    let first = read((0, 0), None);
    let again = read((0, 0), Some(&first.stamp));
    assert!(matches!(again.content, LocalContent::Unchanged));
    assert_eq!((again.size, again.open_action, &again.stamp), (3, OpenAction::Open, &first.stamp));
    assert!(matches!(read((1, 1), Some(&first.stamp)).content, LocalContent::Text { .. }), "other lines");
    // Another file of the same size and time is put in its place, as `cp -p` and a rename do.
    let modified = std::fs::metadata(&note).unwrap().modified().unwrap();
    let other = fx.tmp.file("home/other", "two");
    std::fs::File::options().write(true).open(&other).unwrap().set_modified(modified).unwrap();
    std::fs::rename(&other, &note).unwrap();
    let after = read((0, 0), Some(&first.stamp));
    assert!(matches!(&after.content, LocalContent::Text { content, .. } if content == "two"));
}

#[test]
fn a_file_with_no_permission_is_not_called_missing() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    let file = fx.tmp.file("home/locked/a.md", "x");
    let inside = repo.join("locked");
    std::fs::create_dir(&inside).unwrap();
    std::fs::write(inside.join("a.md"), "x").unwrap();
    let mode = |path: &std::path::Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(&file, 0);
    // A superuser reads it anyway: there is nothing to see then.
    if std::fs::read(&file).is_err() {
        let kind = |root: &str, path: &str| fx.service.read_local_file(&ws, root, path, 0, 0).err().unwrap().kind;
        assert_eq!(kind("", "~/locked/a.md"), Kind::PermissionDenied);
        mode(&file, 0o644);
        let folder = file.parent().unwrap();
        mode(folder, 0);
        mode(&inside, 0);
        assert_eq!(kind("", "~/locked/a.md"), Kind::PermissionDenied);
        assert_eq!(kind("", "locked/a.md"), Kind::PermissionDenied, "a path below a root");
        mode(folder, 0o755);
        mode(&inside, 0o755);
        assert_eq!(kind("", "~/locked/none.md"), Kind::FileNotFound);
        assert_eq!(kind("", "locked/none.md"), Kind::FileNotFound);
    }
}

/// A PNG header that says `width` by `height`.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut raw = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    raw.extend(width.to_be_bytes());
    raw.extend(height.to_be_bytes());
    raw
}

#[test]
fn images_come_from_a_root_or_the_temp_directory() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    std::fs::write(repo.join("a.png"), png(10, 20)).unwrap();
    std::fs::write(repo.join("big.png"), png(20_000, 1)).unwrap();
    std::fs::write(repo.join("a.txt"), "no").unwrap();
    let temp = fx.tmp.file("tmp/shot.png", png(1, 1));
    let outside = fx.tmp.file("home/a.png", png(1, 1));
    let image = fx.service.read_local_image(&ws, "", "a.png").unwrap();
    assert_eq!((image.info.media_type, image.info.width, image.info.height), ("image/png", 10, 20));
    fx.service.read_local_image(&ws, "", temp.to_str().unwrap()).unwrap();
    let kind = |path: &str| fx.service.read_local_image(&ws, "", path).err().unwrap().kind;
    assert_eq!(kind(outside.to_str().unwrap()), Kind::ImagePathNotAllowed);
    assert_eq!(kind("big.png"), Kind::ImageTooLarge);
    assert_eq!(kind("a.txt"), Kind::ImageUnsupported);
    assert_eq!(kind("../home/a.png"), Kind::ImagePathNotAllowed);
    assert_eq!(kind("none.png"), Kind::ImageNotFound);
}

#[test]
fn open_files_report_changes_and_stay_inside_the_root() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    std::fs::write(repo.join("a"), "1").unwrap();
    fx.tmp.file("outside", "secret");
    std::os::unix::fs::symlink(fx.tmp.path("outside"), repo.join("out")).unwrap();
    let file = |path: &str| OpenFileRef { workspace_id: ws.id.clone(), root_name: "repo".to_owned(), path: path.to_owned() };
    let mut open = OpenFiles::new();
    let files = [file("a"), file("later"), file("out"), file("../outside")];
    let count = open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", &files).unwrap();
    assert_eq!(count, 2);
    assert!(open.poll(false).is_empty());
    std::fs::write(repo.join("a"), "22").unwrap();
    std::fs::write(repo.join("later"), "new").unwrap();
    let changes = open.poll(false);
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| !c.deleted && !c.stamp.version.is_empty()));

    std::fs::remove_file(repo.join("a")).unwrap();
    std::os::unix::fs::symlink(fx.tmp.path("outside"), repo.join("a")).unwrap();
    let changes = open.poll(false);
    assert!(changes[0].deleted && changes[0].stamp.version.is_empty(), "a link out of the root was followed");

    let mut removed = ws.clone();
    removed.roots.clear();
    open.retain_roots(&removed);
    assert!(open.is_empty());
    let many: Vec<_> = (0..257).map(|i| file(&format!("f{i}"))).collect();
    let err = open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", &many).err().unwrap();
    assert_eq!(err.kind, Kind::TooManyOpenFiles);
    open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", &[file("later")]).unwrap();
    open.drop_owner("c");
    assert!(open.is_empty());
}
