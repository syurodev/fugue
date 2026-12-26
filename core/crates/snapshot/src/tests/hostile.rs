//! A work tree and a user configuration built to make git run something, and a repository of the
//! user that a snapshot must not touch.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{git, script, write, Fixture};

/// Every file below `dir` with its content, mode and change time.
fn state(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, u32, std::time::SystemTime)> {
    use std::os::unix::fs::MetadataExt;
    let mut out = BTreeMap::new();
    let mut walk = vec![dir.to_path_buf()];
    while let Some(dir) = walk.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let meta = std::fs::symlink_metadata(entry.path()).unwrap();
            if meta.is_dir() {
                walk.push(entry.path());
            }
            let data = if meta.is_file() { std::fs::read(entry.path()).unwrap() } else { Vec::new() };
            out.insert(entry.path(), (data, meta.mode(), meta.modified().unwrap()));
        }
    }
    out
}

/// A program that leaves a mark when anything runs it.
fn trap(fx: &Fixture, name: &str) -> (String, PathBuf) {
    let (program, mark) = (fx.temp.0.join(format!("{name}.sh")), fx.temp.0.join(format!("{name}.ran")));
    script(&program, &format!("touch '{}'\nexit 0", mark.display()));
    (program.display().to_string(), mark)
}

const SETTINGS: [&str; 9] = [
    "core.fsmonitor",
    "core.pager",
    "core.sshCommand",
    "core.editor",
    "core.askPass",
    "credential.helper",
    "diff.external",
    "diff.evil.textconv",
    "diff.evil.command",
];

/// Settings and attributes that name the trap wherever git can be told to run a program.
fn poison(fx: &Fixture, config: &Path, program: &str) {
    let mut text = std::fs::read_to_string(config).unwrap_or_default();
    let file = |key: &str| {
        let (section, name) = key.rsplit_once('.').unwrap();
        match section.split_once('.') {
            Some((outer, inner)) => format!("[{outer} \"{inner}\"]\n\t{name} = {program}\n"),
            None => format!("[{section}]\n\t{name} = {program}\n"),
        }
    };
    for key in SETTINGS {
        text.push_str(&file(key));
    }
    for filter in ["clean", "smudge", "process"] {
        text.push_str(&file(&format!("filter.evil.{filter}")));
    }
    let hooks = fx.temp.0.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in ["post-index-change", "reference-transaction", "pre-auto-gc", "post-checkout", "fsmonitor-watchman"] {
        script(&hooks.join(hook), &format!("exec '{program}'"));
    }
    text.push_str(&format!("[core]\n\thooksPath = {}\n", hooks.display()));
    std::fs::write(config, text).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hostile_repository_runs_nothing_and_is_left_as_it_was() {
    let fx = Fixture::new();
    let (program, mark) = trap(&fx, "repo");
    git(&fx.tree, &["init", "-q", "--template="]);
    write(&fx.tree, "a.txt", "one\n");
    write(&fx.tree, ".gitattributes", "* filter=evil diff=evil text=auto eol=lf ident\n");
    git(&fx.tree, &["add", "-A"]);
    git(&fx.tree, &["commit", "-qm", "init"]);
    let included = fx.temp.0.join("included");
    poison(&fx, &included, &program);
    poison(&fx, &fx.tree.join(".git/config"), &program);
    let config = fx.tree.join(".git/config");
    let text = std::fs::read_to_string(&config).unwrap() + &format!("[include]\n\tpath = {}\n", included.display());
    std::fs::write(&config, text).unwrap();
    std::fs::create_dir_all(fx.tree.join(".git/hooks")).unwrap();
    script(&fx.tree.join(".git/hooks/post-index-change"), &format!("exec '{program}'"));
    write(&fx.tree, ".git/info/attributes", "* filter=evil diff=evil\n");
    // The user's own git is in the middle of something.
    write(&fx.tree, ".git/index.lock", "held");
    let before = state(&fx.tree.join(".git"));

    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a.txt", "two\r\n$Id$\n");
    let end = turns.end("s", "t", Some(&id)).await;
    turns.maintain().await.unwrap();

    assert_eq!(end.content.unwrap().files.len(), 1);
    assert_eq!(turns.baseline("s", &fx.tree.join("a.txt")).content, "one");
    assert!(!mark.exists(), "a program of the repository ran");
    assert_eq!(state(&fx.tree.join(".git")), before, "the repository of the user changed");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_users_global_configuration_gives_only_its_ignore_and_attributes_files() {
    let fx = Fixture::new();
    let (program, mark) = trap(&fx, "global");
    let trace = fx.temp.0.join("trace2.log");
    poison(&fx, &fx.home.join(".gitconfig"), &program);
    let text = std::fs::read_to_string(fx.home.join(".gitconfig")).unwrap()
        + &format!(
            "[core]\n\texcludesFile = ~/my-ignore\n\tattributesFile = ~/my-attributes\n\tautocrlf = true\n[trace2]\n\tnormalTarget = {}\n",
            trace.display()
        );
    std::fs::write(fx.home.join(".gitconfig"), text).unwrap();
    write(&fx.home, "my-ignore", "*.secret\n");
    write(&fx.home, "my-attributes", "* filter=evil diff=evil text eol=lf\n");
    write(&fx.tree, "a.txt", "one\r\n");
    write(&fx.tree, "b.secret", "s\n");

    let engine = fx.engine().await;
    let first = engine.snap().await;
    assert_eq!(engine.paths(&first.tree), ["a.txt"], "the user's ignore file is honoured");
    let blob = git(&engine.repo.git_dir, &["--git-dir=.", "cat-file", "blob", &format!("{}:a.txt", first.tree)]);
    assert_eq!(blob, b"one\r\n", "no attribute rewrote the content");
    write(&fx.tree, "a.txt", "two\r\n");
    let second = engine.snap().await;
    assert_eq!(engine.diff(&first.tree, &second.tree).await.len(), 1);
    assert!(!mark.exists(), "a program of the user's configuration ran");
    assert!(!trace.exists(), "the user's configuration reached a command");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_planted_in_a_shadow_repository_does_not_run() {
    let fx = Fixture::new();
    let (program, mark) = trap(&fx, "shadow");
    write(&fx.tree, "a.txt", "one\n");
    let engine = fx.engine().await;
    engine.snap().await;
    let shadow = engine.repo.git_dir.clone();
    std::fs::create_dir_all(shadow.join("hooks")).unwrap();
    for hook in ["post-index-change", "reference-transaction", "pre-auto-gc"] {
        script(&shadow.join("hooks").join(hook), &format!("exec '{program}'"));
    }
    poison(&fx, &shadow.join("config"), &program);
    // The same host, which does not write its configuration again: each command overrides it.
    write(&fx.tree, "a.txt", "changed\n");
    engine.snap().await;
    assert!(!mark.exists(), "a planted program ran");
    drop(engine);
    // A host that starts again writes the configuration whole.
    let engine = fx.engine().await;
    write(&fx.tree, "a.txt", "two\n");
    write(&fx.tree, "b.txt", "new\n");
    engine.snap().await;
    assert!(!mark.exists());
    let config = std::fs::read_to_string(shadow.join("config")).unwrap();
    assert!(!config.contains("evil") && !config.contains(&program), "{config}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nested_repository_is_skipped_and_runs_nothing() {
    let fx = Fixture::new();
    let (program, mark) = trap(&fx, "nested");
    let nested = fx.tree.join("sub");
    write(&nested, "code", "c\n");
    git(&nested, &["init", "-q", "--template="]);
    git(&nested, &["add", "-A"]);
    git(&nested, &["commit", "-qm", "init"]);
    poison(&fx, &nested.join(".git/config"), &program);
    write(&fx.tree, "top", "t\n");
    let engine = fx.engine().await;
    let taken = engine.snap().await;
    assert_eq!(engine.paths(&taken.tree), ["top"]);
    assert_eq!(taken.skipped.len(), 1);
    assert_eq!((taken.skipped[0].path.as_slice(), taken.skipped[0].reason.as_str()), (&b"sub"[..], "nested_repo"));
    assert!(!mark.exists());
}

/// Every object a shadow repository holds, joined.
fn everything(shadow: &Path) -> Vec<u8> {
    git(shadow, &["--git-dir=.", "cat-file", "--batch-all-objects", "--batch"])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_replaced_by_a_link_is_not_followed_out_of_the_project() {
    let fx = Fixture::new();
    let outside = fx.temp.0.join("outside");
    write(&outside, "f", "OUTSIDE-CONTENT\n");
    write(&fx.tree, "d/f", "inside\n");
    let engine = fx.engine().await;
    let first = engine.snap().await;
    std::fs::remove_dir_all(fx.tree.join("d")).unwrap();
    std::os::unix::fs::symlink(&outside, fx.tree.join("d")).unwrap();
    let second = engine.snap().await;
    assert_eq!(engine.paths(&second.tree), ["d"], "the link itself is recorded");
    let changes = engine.diff(&first.tree, &second.tree).await;
    assert_eq!(super::named(&changes), [("d".to_owned(), "added"), ("d/f".to_owned(), "deleted")]);
    let held = everything(&engine.repo.git_dir);
    assert!(!held.windows(15).any(|w| w == b"OUTSIDE-CONTENT"), "content from outside was read");
    // And back again.
    std::fs::remove_file(fx.tree.join("d")).unwrap();
    write(&fx.tree, "d/f", "inside again\n");
    assert_eq!(engine.paths(&engine.snap().await.tree), ["d/f"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_moved_away_and_linked_back_is_recorded_as_the_link() {
    let fx = Fixture::new();
    let outside = fx.temp.0.join("moved");
    write(&fx.tree, "d/f", "same\n");
    let engine = fx.engine().await;
    let first = engine.snap().await;
    // The file git knows is unchanged on disk, only reached through a link now.
    std::fs::rename(fx.tree.join("d"), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, fx.tree.join("d")).unwrap();
    let second = engine.snap().await;
    assert_eq!(engine.paths(&second.tree), ["d"]);
    assert_eq!(engine.diff(&first.tree, &second.tree).await.len(), 2);

    // Also when the link itself is ignored, so nothing new takes the directory's place.
    std::fs::remove_file(fx.tree.join("d")).unwrap();
    std::fs::rename(&outside, fx.tree.join("d")).unwrap();
    engine.snap().await;
    std::fs::rename(fx.tree.join("d"), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, fx.tree.join("d")).unwrap();
    write(&fx.tree, ".gitignore", "/d\n");
    assert_eq!(engine.paths(&engine.snap().await.tree), [".gitignore"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_data_directory_inside_a_project_is_never_read() {
    let fx = Fixture::new();
    let data = fx.tree.join("app-data");
    write(&data, "token", "PRIVATE-TOKEN\n");
    write(&fx.tree, "a", "1\n");
    let mut config = fx.config(crate::limits::Limits::default()).await;
    config.dir = data.join("snapshots");
    config.protected = vec![data.clone()];
    let store = crate::store::Store::new(config);
    assert!(store.repo(&data).is_err(), "a project inside the data directory is refused");
    let engine = super::Engine::new(store, &fx.tree).await;
    let first = engine.snap().await;
    assert_eq!(engine.paths(&first.tree), ["a"]);
    write(&fx.tree, "a", "2\n");
    assert_eq!(engine.paths(&engine.snap().await.tree), ["a"]);
    assert!(!everything(&engine.repo.git_dir).windows(13).any(|w| w == b"PRIVATE-TOKEN"));
}
