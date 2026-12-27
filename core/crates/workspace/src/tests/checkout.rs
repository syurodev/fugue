//! The branch and worktree read from the files of a repository, sound and hostile ones.

#![allow(clippy::disallowed_methods)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use super::TempDir;
use crate::{read_git_branch, read_git_checkout};

fn branch(dir: &Path) -> Option<String> {
    read_git_branch(dir.to_str().unwrap())
}

/// The branch and the worktree.
fn checkout(dir: &Path) -> (String, String) {
    let found = read_git_checkout(dir);
    (found.branch, found.worktree)
}

fn at(branch: &str, worktree: &Path) -> (String, String) {
    (branch.to_owned(), worktree.to_str().unwrap().to_owned())
}

fn nothing() -> (String, String) {
    (String::new(), String::new())
}

#[test]
fn the_branch_of_a_repository_and_of_a_worktree() {
    let dir = TempDir::new();
    let root = dir.0.clone();
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git/worktrees/w")).unwrap();
    fs::create_dir_all(repo.join("src/deep")).unwrap();
    fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/AB-1 \n").unwrap();
    fs::write(repo.join(".git/worktrees/w/HEAD"), "ref: refs/heads/other\n").unwrap();
    assert_eq!(branch(&repo).as_deref(), Some("feat/AB-1"));
    assert_eq!(branch(&repo.join("src/deep")).as_deref(), Some("feat/AB-1"));
    assert_eq!(branch(&repo.join("src/deep/../gone/..")).as_deref(), Some("feat/AB-1"));
    let padded = format!("  {}  ", repo.display());
    assert_eq!(read_git_branch(&padded).as_deref(), Some("feat/AB-1"));

    let worktree = root.join("worktree");
    fs::create_dir_all(&worktree).unwrap();
    for gitdir in [format!("gitdir: {}\n", repo.join(".git/worktrees/w").display()), "gitdir: ../repo/.git/worktrees/w".into()] {
        fs::write(worktree.join(".git"), gitdir).unwrap();
        assert_eq!(branch(&worktree).as_deref(), Some("other"));
    }

    fs::write(repo.join(".git/HEAD"), "0123456789012345678901234567890123456789\n").unwrap();
    assert_eq!(branch(&repo), None);
    assert_eq!(read_git_branch("  "), None);
    assert_eq!(branch(&root), None);
}

#[test]
fn a_hostile_repository_gives_no_branch_and_does_not_block() {
    let dir = TempDir::new();
    let root = dir.0.clone();
    let outer = root.join("outer");
    let inner = outer.join("inner");
    fs::create_dir_all(outer.join(".git")).unwrap();
    fs::create_dir_all(inner.join(".git")).unwrap();
    fs::write(outer.join(".git/HEAD"), "ref: refs/heads/outer\n").unwrap();
    let head = inner.join(".git/HEAD");

    // The repository around a broken one is not the answer.
    assert_eq!(branch(&inner), None);
    assert_eq!(checkout(&inner), nothing());
    fs::write(&head, "ref: refs/remotes/origin/main\n").unwrap();
    assert_eq!(checkout(&inner), nothing());
    let long = format!("ref: refs/heads/{}", "b".repeat(4096));
    fs::write(&head, long).unwrap();
    assert_eq!(branch(&inner), None);
    fs::remove_file(&head).unwrap();
    symlink(outer.join(".git/HEAD"), &head).unwrap();
    assert_eq!(branch(&inner), None);
    fs::remove_file(&head).unwrap();
    assert!(Command::new("mkfifo").arg(&head).status().unwrap().success());
    assert_eq!(branch(&inner), None);
    fs::remove_dir_all(inner.join(".git")).unwrap();
    fs::write(inner.join(".git"), "not a link").unwrap();
    assert_eq!(branch(&inner), None);
    fs::write(inner.join(".git"), "gitdir:   ").unwrap();
    assert_eq!(branch(&inner), None);
    // A link to nothing, and one through a file, are not the lack of a repository either.
    for target in [root.join("gone"), outer.join(".git/HEAD/below")] {
        fs::remove_file(inner.join(".git")).unwrap();
        symlink(target, inner.join(".git")).unwrap();
        assert_eq!(branch(&inner), None);
    }
    // Nor is one that cannot be looked at, such as a link to itself.
    fs::remove_file(inner.join(".git")).unwrap();
    symlink(".git", inner.join(".git")).unwrap();
    assert_eq!(checkout(&inner), nothing());
    // A file over the bound is not read, also when what it starts with would do.
    fs::remove_file(inner.join(".git")).unwrap();
    fs::create_dir(inner.join(".git")).unwrap();
    fs::write(&head, format!("ref: refs/heads/x{}", " ".repeat(4096))).unwrap();
    assert_eq!(checkout(&inner), nothing());
    // A HEAD that names no branch and no commit gives no worktree either.
    let linked = dir.dir("linked");
    fs::create_dir_all(outer.join(".git/worktrees/w")).unwrap();
    fs::write(outer.join(".git/worktrees/w/HEAD"), "garbage\n").unwrap();
    fs::write(outer.join(".git/worktrees/w/commondir"), "../..\n").unwrap();
    fs::write(linked.join(".git"), format!("gitdir: {}\n", outer.join(".git/worktrees/w").display())).unwrap();
    assert_eq!(checkout(&linked), nothing());
    assert_eq!(branch(&outer).as_deref(), Some("outer"));
}

/// What git itself says of `dir`, the way the Go host asks it.
fn asked(git: &Path, dir: &Path) -> (String, String) {
    let args = ["rev-parse", "--show-toplevel", "--git-dir", "--git-common-dir", "--abbrev-ref", "HEAD"];
    let out = Command::new(git).args(args).current_dir(dir).env_clear().output().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let [top, git_dir, common, branch] = out.trim().lines().collect::<Vec<_>>()[..] else { return nothing() };
    let absolute = |path: &str| fs::canonicalize(dir.join(path)).unwrap();
    let branch = if branch == "HEAD" { "" } else { branch };
    let worktree = if absolute(git_dir) == absolute(common) { "" } else { top };
    (branch.to_owned(), worktree.to_owned())
}

#[test]
fn the_checkout_is_the_one_git_reports() {
    let path = std::env::var_os("PATH").unwrap();
    let git = std::env::split_paths(&path).map(|at| at.join("git")).find(|at| at.is_file()).unwrap();
    let dir = TempDir::new();
    let (main, linked, loose, apart) = (dir.dir("main"), dir.path("linked"), dir.path("loose"), dir.dir("apart"));
    let run = |at: &Path, args: &[&str]| {
        let fixed = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        let ran = Command::new(&git).args(fixed).args(args).current_dir(at).env_clear().env("HOME", &dir.0).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
    };
    run(&main, &["init", "-q", "-b", "trunk"]);
    fs::write(main.join("a"), "a").unwrap();
    run(&main, &["add", "a"]);
    run(&main, &["commit", "-q", "-m", "a"]);
    run(&main, &["worktree", "add", "-q", "-b", "feat/side", linked.to_str().unwrap()]);
    run(&main, &["worktree", "add", "-q", "--detach", loose.to_str().unwrap()]);
    run(&apart, &["init", "-q", "-b", "solo", "--separate-git-dir", dir.path("apart.git").to_str().unwrap()]);
    fs::write(apart.join("a"), "a").unwrap();
    run(&apart, &["add", "a"]);
    run(&apart, &["commit", "-q", "-m", "a"]);
    let deep = dir.dir("linked/deep");

    for (place, expected) in [
        (&main, ("trunk".to_owned(), String::new())),
        (&linked, at("feat/side", &linked)),
        (&deep, at("feat/side", &linked)),
        (&loose, at("", &loose)),
        (&apart, ("solo".to_owned(), String::new())),
        (&dir.0, nothing()),
    ] {
        assert_eq!(checkout(place), expected, "{}", place.display());
        assert_eq!(asked(&git, place), expected, "git of {}", place.display());
    }
}

#[test]
fn a_name_that_could_mislead_is_not_given() {
    let dir = TempDir::new();
    let repo = dir.dir("repo");
    let head = |name: &str| {
        dir.file("repo/.git/HEAD", format!("ref: refs/heads/{name}\n"));
        (read_git_checkout(&repo).branch, branch(&repo))
    };
    let kept = |name: &str| (name.to_owned(), Some(name.to_owned()));
    let dropped = (String::new(), None);
    let longest = "b".repeat(255);
    for name in [longest.as_str(), "feat/\u{e9}", "emoji/\u{1f469}\u{200d}\u{1f4bb}", "a\u{200c}b"] {
        assert_eq!(head(name), kept(name), "{name:?}");
    }
    let long = "b".repeat(256);
    // Escape, newline, right-to-left override, zero width space, line separator, byte order mark.
    let hidden = ["a\u{1b}[2J", "a\nb", "a\u{202e}b", "a\u{200b}b", "a\u{2028}b", "a\u{feff}b"];
    for name in hidden.into_iter().chain([long.as_str(), ".invalid", ""]) {
        assert_eq!(head(name), dropped, "{name:?}");
    }
    // The worktree of such a branch is still where the session is, but not one with such a name.
    for (folder, given) in [("plain tree", true), ("bad\u{202e}tree", false)] {
        let top = dir.dir(folder);
        dir.file("repo/.git/worktrees/w/HEAD", "ref: refs/heads/a\u{202e}b\n");
        dir.file("repo/.git/worktrees/w/commondir", "../..\n");
        fs::write(top.join(".git"), format!("gitdir: {}\n", repo.join(".git/worktrees/w").display())).unwrap();
        let expected = if given { at("", &top) } else { nothing() };
        assert_eq!(checkout(&top), expected, "{folder:?}");
        // A git directory that is its own common one is not a linked worktree.
        dir.file("repo/.git/worktrees/w/commondir", ".\n");
        assert_eq!(checkout(&top), nothing());
    }
}
