//! The branch read from the files of a repository, sound and hostile ones.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use super::scratch;
use crate::read_git_branch;

fn branch(dir: &Path) -> Option<String> {
    read_git_branch(dir.to_str().unwrap())
}

#[test]
fn the_branch_of_a_repository_and_of_a_worktree() {
    let root = scratch();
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
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_hostile_repository_gives_no_branch_and_does_not_block() {
    let root = scratch();
    let outer = root.join("outer");
    let inner = outer.join("inner");
    fs::create_dir_all(outer.join(".git")).unwrap();
    fs::create_dir_all(inner.join(".git")).unwrap();
    fs::write(outer.join(".git/HEAD"), "ref: refs/heads/outer\n").unwrap();
    let head = inner.join(".git/HEAD");

    // The repository around a broken one is not the answer.
    assert_eq!(branch(&inner), None);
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
    assert_eq!(branch(&outer).as_deref(), Some("outer"));
    fs::remove_dir_all(root).unwrap();
}
