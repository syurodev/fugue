//! What a rule comes to cover leaves the shadow repository and the host's memory, rules files are
//! bounded, and the denied directories the user's git tracks files in are looked into.

use std::os::unix::fs::symlink;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Code;
use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL};

use super::stubs::{config, files, key, Signal};
use super::{chmod, git, held, shadow, turns, write, Fixture};
use crate::limits::Limits;
use crate::repo::owned_by;
use crate::turns::{BaselineStatus, Root};

const SECRET: &str = "TOKEN-THAT-MUST-STAY";

#[tokio::test(flavor = "multi_thread")]
async fn what_a_turn_has_a_rule_cover_is_pruned_and_forgotten_when_it_ends() {
    let fx = Fixture::new();
    write(&fx.tree, ".env", SECRET);
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, ".env", format!("{SECRET}2"));
    turns.end("s", "t1", Some(&id)).await;
    let env = fx.tree.join(".env");
    assert_eq!(turns.baseline("s", &env).status, BaselineStatus::Available);

    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, ".gitignore", ".env\n");
    turns.end("s", "t2", Some(&id)).await;
    let shadow = shadow(&fx.data, &fx.tree);
    assert!(!held(&shadow, SECRET), "the content outlived the turn");
    assert_eq!(turns.baseline("s", &env).status, BaselineStatus::None);
    assert!(!shadow.join("fugue-prune-due").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prune_waits_for_the_snapshots_that_hold_the_content_and_no_others() {
    let fx = Fixture::new();
    write(&fx.tree, ".env", SECRET);
    let (turns, _) = fx.turns().await;
    let first = turns.begin("a", &fx.roots()).await.unwrap();
    write(&fx.tree, ".gitignore", ".env\n");
    let second = turns.begin("b", &fx.roots()).await.unwrap();
    let shadow = shadow(&fx.data, &fx.tree);
    assert!(held(&shadow, SECRET), "the first turn still compares against it");
    // The second turn goes on while the first ends.
    turns.end("a", "t", Some(&first)).await;
    assert!(!held(&shadow, SECRET));
    turns.discard(&second);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prune_a_host_did_not_get_to_is_done_by_the_next_one() {
    for by_maintenance in [false, true] {
        let fx = Fixture::new();
        write(&fx.tree, ".env", SECRET);
        let (first, _) = fx.turns().await;
        let a = first.begin("a", &fx.roots()).await.unwrap();
        write(&fx.tree, ".gitignore", ".env\n");
        let b = first.begin("b", &fx.roots()).await.unwrap();
        let shadow = shadow(&fx.data, &fx.tree);
        assert!(held(&shadow, SECRET));
        if by_maintenance {
            // Packed while both still hold it: nothing changes after that but the two going.
            first.maintain().await.unwrap();
            assert!(held(&shadow, SECRET));
            first.discard(&a);
            first.discard(&b);
            // Also where the file times do not tell that anything changed: they are coarse.
            let stamp = std::fs::File::options().write(true).open(shadow.join("fugue-packed")).unwrap();
            stamp.set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();
            first.maintain().await.unwrap();
        } else {
            // Gone with its snapshots held, as after a kill: their refs stay.
            std::mem::forget(first);
            let (next, _) = fx.turns().await;
            next.begin("s", &fx.roots()).await.unwrap();
        }
        assert!(!held(&shadow, SECRET), "by maintenance: {by_maintenance}");
        assert!(!shadow.join("fugue-prune-due").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_baseline_read_before_a_rule_covered_its_file_is_not_kept() {
    let fx = Fixture::new();
    write(&fx.tree, ".env", "1\n");
    let release = fx.temp.0.join("release");
    super::stubs::mkfifo(&release);
    let started = Signal::new(&fx.temp.0.join("started"));
    let arm = "*diff-tree*) if [ -e \"$T/flag\" ]; then rm \"$T/flag\"; echo >\"$T/started\"; read x <\"$T/release\"; fi ;;";
    let (turns, _) = turns(config(&fx, Limits::default(), arm).await);
    let turns = Arc::new(turns);
    let id = turns.begin("a", &fx.roots()).await.unwrap();
    write(&fx.tree, ".env", "2\n");
    write(&fx.temp.0, "flag", "");
    let (host, id) = (Arc::clone(&turns), id);
    let ending = tokio::spawn(async move { host.end("a", "t", Some(&id)).await });
    started.wait(1).await;
    // The end of the first turn holds the repository; another turn waits for it, and it is served
    // before the first one reads the content.
    write(&fx.tree, ".gitignore", ".env\n");
    let (host, roots) = (Arc::clone(&turns), fx.roots());
    let beginning = tokio::spawn(async move { host.begin("b", &roots).await });
    let gate = turns.store.repo(&fx.tree).unwrap().gate();
    // The repository itself, the one that holds it, the one that waits and this.
    while Arc::strong_count(&gate) < 4 {
        tokio::task::yield_now().await;
    }
    tokio::task::spawn_blocking(move || std::fs::write(release, "\n").unwrap()).await.unwrap();
    assert_eq!(files(&ending.await.unwrap()), [".env"]);
    beginning.await.unwrap().unwrap();
    assert_eq!(turns.baseline("a", &fx.tree.join(".env")).status, BaselineStatus::None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_git_refuses_under_any_spelling_is_left_out_before_an_import() {
    for name in [".gitmodules:x", ".gitmodules::$DATA", "gitmod~1:y", "sub\\.gitmodules"] {
        let fx = Fixture::new();
        for n in 0..300 {
            write(&fx.tree, &format!("f{n}"), "1\n");
        }
        symlink("f0", fx.tree.join(name)).unwrap();
        let real = super::stubs::real();
        let arm = format!("*fast-import*) '{}' \"$@\" || {{ echo >\"$T/failed\"; exit 1; }}; exit 0 ;;", real.display());
        let (turns, _) = turns(config(&fx, Limits::default(), &arm).await);
        let id = turns.begin("s", &fx.roots()).await.unwrap();
        write(&fx.tree, "f1", "2\n");
        assert_eq!(files(&turns.end("s", "t", Some(&id)).await), ["f1"], "{name}");
        assert!(!fx.temp.0.join("failed").exists(), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_that_git_stops_leaves_no_report() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let arm = "*fast-import*) echo x >\"$G/fast_import_crash_1\"; exit 128 ;;";
    let (turns, _) = turns(config(&fx, Limits::default(), arm).await);
    assert_eq!(turns.begin("s", &fx.roots()).await.unwrap_err().code(), Code::Unavailable);
    assert!(!shadow(&fx.data, &fx.tree).join("fast_import_crash_1").exists(), "the report names the files");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_very_large_file_where_git_reads_its_rules_is_refused_before_git_runs() {
    let big = [".gitignore", "sub/.gitignore", "sub/.gitattributes", "n/.git/HEAD", "n/.git/commondir", "linked/.gitignore"];
    for at in big {
        let fx = Fixture::new();
        write(&fx.tree, "sub/a", "1\n");
        write(&fx.tree, "n/.git/HEAD", "ref: refs/heads/main\n");
        std::fs::create_dir_all(fx.tree.join("linked")).unwrap();
        let mut path = fx.tree.join(at);
        if at == "linked/.gitignore" {
            symlink(fx.temp.0.join("elsewhere"), &path).unwrap();
            path = fx.temp.0.join("elsewhere");
        }
        // Sparse, so it costs the test nothing: git would hold all of it.
        let size = if at.contains(".git/") { 5_000 } else { 2 << 20 };
        std::fs::File::create(path).unwrap().set_len(size).unwrap();
        let (turns, _) = fx.turns().await;
        let err = turns.begin("s", &fx.roots()).await.unwrap_err();
        assert_eq!(err.code(), Code::FailedPrecondition, "{at}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_odd_rules_file_above_the_directory_makes_the_turn_partial_and_no_worse() {
    for how in ["directory", "large", "unreadable", "large exclude"] {
        let fx = Fixture::new();
        git(&fx.tree, &["init", "-q"]);
        let session = fx.tree.join("sub");
        write(&session, "a", "1\n");
        let mut rules = b"secret\n".to_vec();
        rules.resize(2 << 20, b'#');
        match how {
            "directory" => std::fs::create_dir(fx.tree.join(".gitignore")).unwrap(),
            "large" => write(&fx.tree, ".gitignore", &rules),
            "large exclude" => write(&fx.tree, ".git/info/exclude", &rules),
            _ => {
                write(&fx.tree, ".gitignore", "x\n");
                chmod(&fx.tree.join(".gitignore"), 0o000);
            }
        }
        let ignored = how.starts_with("large");
        if ignored {
            write(&session, "secret", SECRET);
        }
        let (turns, _) = fx.turns().await;
        let id = turns.begin("s", &[Root::single(&session)]).await.unwrap();
        write(&session, "a", "2\n");
        let end = turns.end("s", "t", Some(&id)).await;
        assert_eq!((files(&end), end.metadata.status.as_str()), (vec!["a".to_owned()], TURN_DIFF_PARTIAL), "{how}");
        // git still reads a large one, so what it names stays out.
        assert!(!held(&shadow(&fx.data, &session), SECRET), "{how}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_git_directory_that_is_no_repository_hides_nothing() {
    let fx = Fixture::new();
    write(&fx.temp.0, ".git/HEAD", "ref: refs/heads/main\n");
    write(&fx.temp.0, ".gitignore", "a\n");
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", "2\n");
    assert_eq!(files(&turns.end("s", "t", Some(&id)).await), ["a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_its_repository_ignores_is_recorded_by_itself() {
    // Its rules still name what is secret. Where they ignore any name, nothing is, and that is said.
    for (rules, want) in [("scratch/\n.env\n", (vec!["a".to_owned()], TURN_DIFF_COMPLETE)), ("*\n", (Vec::new(), TURN_DIFF_PARTIAL))] {
        let fx = Fixture::new();
        git(&fx.tree, &["init", "-q"]);
        write(&fx.tree, ".gitignore", rules);
        let session = fx.tree.join("scratch");
        write(&session, "a", "1\n");
        write(&session, ".env", SECRET);
        let (turns, _) = fx.turns().await;
        let id = turns.begin("s", &[Root::single(&session)]).await.unwrap();
        write(&session, "a", "2\n");
        let end = turns.end("s", "t", Some(&id)).await;
        assert_eq!((files(&end), end.metadata.status.as_str()), (want.0, want.1), "{rules}");
        assert!(!held(&shadow(&fx.data, &session), SECRET), "{rules}");
    }
}

#[test]
fn a_repository_of_another_owner_is_passed_over_and_said_to_be_unknown() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    let owner = std::fs::metadata(&fx.tree).unwrap().uid();
    let protected = crate::exclude::Protected::new(&[], None);
    let own = owned_by(&fx.tree, &protected, Some(owner));
    assert!(own.git_dir.is_some() && !own.unknown);
    let other = owned_by(&fx.tree, &protected, Some(owner + 1));
    assert!(other.git_dir.is_none() && other.unknown);
}

#[tokio::test(flavor = "multi_thread")]
async fn files_of_a_denied_directory_do_not_count_against_the_file_ceiling() {
    let fx = Fixture::new();
    tracks_build(&fx, "");
    for n in 0..30 {
        write(&fx.tree, &format!("build/n{n}"), "1\n");
    }
    let limits = Limits { max_files: 20, max_denied_files: 5, ..Limits::default() };
    let (turns, _) = turns(fx.config(limits).await);
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "build/main.go", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!((files(&end), end.metadata.status.as_str()), (vec!["build/main.go".to_owned()], TURN_DIFF_PARTIAL));
}

/// A repository that tracks `build/main.go`.
fn tracks_build(fx: &Fixture, rules: &str) {
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, ".gitignore", rules);
    write(&fx.tree, "build/main.go", "1\n");
    git(&fx.tree, &["add", "-f", "-A"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_file_beside_a_tracked_one_of_a_denied_directory_is_recorded_and_scanned() {
    for (rules, want) in [("*.o\n", vec!["build/new.go"]), ("build/\n", Vec::new())] {
        let fx = Fixture::new();
        tracks_build(&fx, rules);
        let (turns, _) = fx.turns().await;
        let id = turns.begin("s", &fx.roots()).await.unwrap();
        write(&fx.tree, "build/new.go", format!("k = \"{}\"\n", key()));
        write(&fx.tree, "build/x.o", "o\n");
        write(&fx.tree, "build/node_modules/z", "z\n");
        write(&fx.tree, "pkg/build/p", "p\n");
        let end = turns.end("s", "t", Some(&id)).await;
        assert_eq!((files(&end), end.metadata.status.as_str()), (want.iter().map(ToString::to_string).collect(), TURN_DIFF_COMPLETE));
        assert_eq!(end.notice.map(|(metadata, _)| metadata.findings), (!want.is_empty()).then_some(1), "{rules}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_directory_with_a_tracked_file_is_not_listed_through() {
    let fx = Fixture::new();
    tracks_build(&fx, "build/\n");
    let arm = "*ls-files*--others*) echo \"$*\" >>\"$T/args\" ;;";
    let (turns, _) = turns(config(&fx, Limits::default(), arm).await);
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "build/main.go", "2\n");
    assert_eq!(files(&turns.end("s", "t", Some(&id)).await), ["build/main.go"]);
    let args = std::fs::read_to_string(fx.temp.0.join("args")).unwrap();
    assert!(!args.contains("!/build/"), "{args}");
}

#[tokio::test(flavor = "multi_thread")]
async fn denied_directories_with_very_long_paths_do_not_overflow_the_command() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    // 130 paths of some 550 bytes: within the path limit of every system, over the bound together.
    let deep = format!("{0}/{0}/{0}", "d".repeat(180));
    for n in 0..130 {
        write(&fx.tree, &format!("{deep}/{n:03}/build/t"), "1\n");
    }
    git(&fx.tree, &["add", "-f", "-A"]);
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, &format!("{deep}/000/build/new"), "n\n");
    write(&fx.tree, &format!("{deep}/129/build/new"), "n\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!((end.metadata.files_added, end.metadata.status.as_str()), (1, TURN_DIFF_PARTIAL));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_covers_a_file_is_followed_also_when_there_are_too_many() {
    let fx = Fixture::new();
    tracks_build(&fx, "");
    write(&fx.tree, "build/env", SECRET);
    let limits = Limits { max_denied_files: 1, ..Limits::default() };
    let (turns, _) = turns(fx.config(limits).await);
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, ".gitignore", "build/env\n");
    write(&fx.tree, "build/one", "1\n");
    write(&fx.tree, "build/two", "2\n");
    turns.end("s", "t", Some(&id)).await;
    assert!(!held(&shadow(&fx.data, &fx.tree), SECRET));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_directory_with_tracked_files_that_became_a_link_is_no_obstacle() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, "build/build/t", "1\n");
    git(&fx.tree, &["add", "-f", "-A"]);
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    std::fs::rename(fx.tree.join("build"), fx.temp.0.join("moved")).unwrap();
    symlink(fx.temp.0.join("moved"), fx.tree.join("build")).unwrap();
    let end = turns.end("s", "t", Some(&id)).await;
    assert!(files(&end).contains(&"build/build/t".to_owned()), "{:?}", files(&end));
}

#[tokio::test(flavor = "multi_thread")]
async fn too_many_untracked_files_beside_tracked_ones_make_the_turn_partial() {
    let fx = Fixture::new();
    tracks_build(&fx, "");
    let limits = Limits { max_denied_files: 2, ..Limits::default() };
    let (turns, _) = turns(fx.config(limits).await);
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "build/main.go", "2\n");
    for n in 0..3 {
        write(&fx.tree, &format!("build/out{n}"), "o\n");
    }
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!((files(&end), end.metadata.status.as_str()), (vec!["build/main.go".to_owned()], TURN_DIFF_PARTIAL));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_there_in_a_directory_opened_during_the_turn_is_not_reported_as_new() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, "a", "1\n");
    write(&fx.tree, "build/old", "1\n");
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", "2\n");
    write(&fx.tree, "build/new", "n\n");
    // A file that only bears such a name is in no such directory.
    write(&fx.tree, "bin/out", "o\n");
    git(&fx.tree, &["add", "-f", "build/new", "bin/out"]);
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!((files(&end), end.metadata.status.as_str()), (vec!["a".to_owned(), "bin/out".to_owned()], TURN_DIFF_PARTIAL));
}

#[tokio::test(flavor = "multi_thread")]
async fn more_denied_directories_than_one_command_takes_back_make_the_turn_partial() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    for n in 0..513 {
        write(&fx.tree, &format!("d{n:03}/build/t"), "1\n");
    }
    git(&fx.tree, &["add", "-f", "-A"]);
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "d000/build/new", "n\n");
    write(&fx.tree, "d512/build/new", "n\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!((files(&end), end.metadata.status.as_str()), (vec!["d000/build/new".to_owned()], TURN_DIFF_PARTIAL));
}
