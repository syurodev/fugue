//! What the host's review found in the engine: protected places resolved as they are now, the home
//! directory's dot entries, projects that are away for a while, the size of an item, and
//! directories that are slow or do not answer.

use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL};
use futures::FutureExt as _;
use tokio::time::timeout;

use super::stubs::{config, files, Signal};
use super::{chmod, git, held, shadow, turns, write, Fixture};
use crate::diff::{Change, ChangeKind};
use crate::discover::NestedBounds;
use crate::limits::Limits;
use crate::looks::Look;
use crate::repo::Repo;
use crate::turns::{turn_diff_item, Root, TurnEnd, Turns};

async fn turn(turns: &Turns, root: &Path, work: impl FnOnce()) -> TurnEnd {
    let id = turns.begin("s", &[Root::single(root)]).await.unwrap();
    work();
    turns.end("s", "t", Some(&id)).await
}

fn caps(turn_cap: Duration) -> Limits {
    Limits { turn_cap, ..Limits::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_protected_place_that_became_a_link_is_covered_where_it_leads() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let mut config = fx.config(Limits::default()).await;
    config.protected.push(fx.tree.join(".ssh"));
    let (turns, _) = turns(config);
    turns.discard(&turns.begin("s", &fx.roots()).await.unwrap());
    // Made a link after the engine was built.
    write(&fx.tree, "keys/id", "KEYMATERIAL\n");
    symlink(fx.tree.join("keys"), fx.tree.join(".ssh")).unwrap();
    let end = turn(&turns, &fx.tree, || write(&fx.tree, "a", "2\n")).await;
    assert_eq!(files(&end), ["a"]);
    assert!(!held(&shadow(&fx.data, &fx.tree), "KEYMATERIAL"), "the key was stored");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_directory_records_no_dot_entry_at_its_top() {
    let fx = Fixture::new();
    let home = &fx.home;
    let hidden = [".unnamed-token", ".some-app/session", ".config/app/secret", "stash/tokens"];
    for name in hidden {
        write(home, name, "HIDDEN before\n");
    }
    symlink(home.join("stash/tokens"), home.join(".tokens")).unwrap();
    write(home, "notes/a", "1\n");
    write(home, "notes/.draft", "1\n");
    let (turns, _) = fx.turns().await;
    let end = turn(&turns, home, || {
        for name in hidden {
            write(home, name, "HIDDEN after\n");
        }
        write(home, "notes/a", "2\n");
        write(home, "notes/.draft", "2\n");
    })
    .await;
    // A dot entry deeper down is a file like any other.
    assert_eq!(files(&end), ["notes/.draft", "notes/a"]);
    assert!(!held(&shadow(&fx.data, home), "HIDDEN"), "a dot entry of the home was stored");

    // A directory that holds the home is held to the same.
    let above = turns.begin("s", &[Root::single(&fx.temp.0)]).await.unwrap();
    write(home, ".unnamed-token", "HIDDEN again\n");
    write(&fx.temp.0, ".not-of-the-home", "1\n");
    let end = turns.end("s", "t", Some(&above)).await;
    assert_eq!(files(&end), [".not-of-the-home"]);
    assert!(!held(&shadow(&fx.data, &fx.temp.0), "HIDDEN"));

    // A project under a dot directory, taken by itself, is recorded.
    let project = home.join(".config/nvim");
    write(&project, "init.lua", "1\n");
    let end = turn(&turns, &project, || write(&project, "init.lua", "2\n")).await;
    assert_eq!((files(&end), end.metadata.status.as_str()), (vec!["init.lua".to_owned()], TURN_DIFF_COMPLETE));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_of_the_home_enters_no_dot_entry_at_its_top() {
    let fx = Fixture::new();
    for dir in [".tool", "project"] {
        write(&fx.home.join(dir), "f", "1\n");
        git(&fx.home.join(dir), &["init", "-q"]);
    }
    let (turns, _) = fx.turns().await;
    let found = turns.nested_repositories(&fx.home, NestedBounds::default()).await.unwrap();
    assert_eq!(found.paths, [fx.home.join("project")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_that_is_away_keeps_its_history() {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    let fx = Fixture::new();
    let project = fx.temp.0.join("volume/project");
    write(&project, "f", "1\n");
    let (turns, clock) = fx.turns().await;
    turns.warm(&[Root::single(&project)]).await.unwrap();
    let kept = shadow(&fx.data, &project);
    std::fs::rename(&project, fx.temp.0.join("aside")).unwrap();
    // Away for a moment: kept.
    clock.advance(DAY);
    assert!(turns.maintain().await.unwrap().removed.is_empty());
    // There but not to be asked about, however long: kept.
    std::fs::rename(fx.temp.0.join("aside"), &project).unwrap();
    chmod(&fx.temp.0.join("volume"), 0o000);
    clock.advance(10 * DAY);
    let report = turns.maintain().await.unwrap();
    chmod(&fx.temp.0.join("volume"), 0o755);
    assert!(report.removed.is_empty() && kept.exists(), "{report:?}");
    // Gone and unused for days: removed.
    std::fs::remove_dir_all(&project).unwrap();
    assert_eq!(turns.maintain().await.unwrap().removed.len(), 1);
    assert!(!kept.exists());
}

#[test]
fn a_list_of_long_paths_is_cut_to_what_an_item_can_hold() {
    for filler in ["d", "<"] {
        let change = |n: usize| Change {
            path: format!("{}/{n}", filler.repeat(600)).into_bytes(),
            kind: ChangeKind::Added,
            mode: String::new(),
            added: 1,
            removed: 0,
        };
        let changes: Vec<Change> = (0..2000).map(change).collect();
        let (metadata, content) = turn_diff_item(&changes, 0);
        let content = content.unwrap();
        // Every byte of a '<' is written as six.
        let size: usize = content.files.iter().map(|f| f.path.replace('<', "\\u003c").len() + 40).sum();
        assert!(size < 1 << 20, "{size}");
        assert!(content.files.len() > 100);
        assert_eq!(content.files.len() + usize::try_from(content.skipped).unwrap(), 2000);
        assert_eq!((metadata.status.as_str(), metadata.files_added), (TURN_DIFF_PARTIAL, 2000));
    }
}

/// An arm that says it got there and then does not answer, for the directory `stuck`.
const HANGS: &str = "*/stuck\\ *ls-files*) echo >>\"$T/entered\"; exec sleep 30 ;;";

#[tokio::test(flavor = "multi_thread")]
async fn a_priming_that_uses_up_its_cap_leaves_the_directory_out_of_the_next_turn() {
    let fx = Fixture::new();
    let stuck = fx.temp.0.join("stuck");
    write(&stuck, "f", "1\n");
    let (turns, _) = turns(config(&fx, caps(Duration::from_millis(300)), HANGS).await);
    assert!(turns.warm(&[Root::single(&stuck)]).await.is_err());
    let refused = turns.begin("s", &[Root::single(&stuck)]).await.unwrap_err();
    assert!(refused.to_string().contains("used up the time cap"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_waits_a_quarter_of_its_cap_for_a_directory_that_is_being_primed() {
    let fx = Fixture::new();
    let stuck = fx.temp.0.join("stuck");
    write(&stuck, "f", "1\n");
    write(&fx.tree, "a", "1\n");
    let (turns, _) = turns(config(&fx, caps(Duration::from_secs(2)), HANGS).await);
    let entered = Signal::new(&fx.temp.0.join("entered"));
    let stuck_root = [Root { label: "stuck".into(), path: stuck }];
    let priming = turns.warm(&stuck_root);
    tokio::pin!(priming);
    tokio::select! {
        _ = &mut priming => panic!("the priming ended"),
        () = entered.wait(1) => {}
    }
    let roots = [Root::single(&fx.tree), stuck_root[0].clone()];
    let started = Instant::now();
    let id = tokio::select! {
        _ = &mut priming => panic!("the priming ended"),
        id = turns.begin("s", &roots) => id.unwrap(),
    };
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(500) && waited < Duration::from_millis(1500), "{waited:?}");
    assert_eq!(turns.left_out(&id).iter().map(|left| left.label.as_str()).collect::<Vec<_>>(), ["stuck"]);
    write(&fx.tree, "a", "2\n");
    assert_eq!(files(&turns.end("s", "t", Some(&id)).await), ["a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_waits_for_a_priming_that_is_soon_done() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let arm = "*ls-files*) if [ -e \"$T/slow\" ]; then rm \"$T/slow\"; echo >>\"$T/entered\"; sleep 0.2; fi ;;";
    let (turns, _) = turns(config(&fx, caps(Duration::from_secs(8)), arm).await);
    write(&fx.temp.0, "slow", "");
    let entered = Signal::new(&fx.temp.0.join("entered"));
    let roots = fx.roots();
    let priming = turns.warm(&roots);
    tokio::pin!(priming);
    tokio::select! {
        _ = &mut priming => panic!("the priming ended"),
        () = entered.wait(1) => {}
    }
    let (primed, id) = tokio::join!(priming, turns.begin("s", &roots));
    primed.unwrap();
    assert!(turns.left_out(&id.unwrap()).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dot_link_that_does_not_answer_holds_up_the_home_only() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    write(&fx.home, "a", "1\n");
    let (turns, _) = turns(fx.config(caps(Duration::from_secs(1))).await);
    // As a dot link of the home that leads to a mount which hangs.
    let out = turns.store.looks().hold(Look::Links, &fx.home).await.unwrap();
    turns.begin("s", &fx.roots()).await.unwrap();
    assert!(turns.begin("s", &[Root::single(&fx.home)]).await.is_err());
    drop(out);
}

#[tokio::test(start_paused = true)]
async fn a_priming_that_ended_is_not_waited_out() {
    let repo = Repo::new("/no/tree".into(), "/no/shadow".into());
    let mut waited = std::pin::pin!(repo.primed_for(Duration::from_secs(2)));
    let priming = repo.priming();
    assert!((&mut waited).now_or_never().is_none());
    drop(priming);
    assert!(timeout(Duration::from_secs(60), &mut waited).await.is_err());
    // A later priming is waited for anew.
    let _again = repo.priming();
    timeout(Duration::from_secs(60), waited).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_readers_of_an_import_keep_the_turn_of_their_directory() {
    let fx = Fixture::new();
    // Each file fills a batch, more than the importer takes while git reads nothing.
    for n in 0..8 {
        std::fs::File::create(fx.tree.join(format!("big-{n}"))).unwrap().set_len(4 << 20).unwrap();
    }
    // It reads one byte, which the readers sent, so they are all started by then.
    let arm = "*fast-import*) head -c 1 >/dev/null; echo >>\"$T/entered\"; exec sleep 30 ;;";
    let (turns, _) = turns(config(&fx, Limits::default(), arm).await);
    let entered = Signal::new(&fx.temp.0.join("entered"));
    let roots = fx.roots();
    let begin = turns.begin("s", &roots);
    tokio::pin!(begin);
    tokio::select! {
        _ = &mut begin => panic!("the import ended"),
        () = entered.wait(1) => {}
    }
    let second = timeout(Duration::from_millis(100), turns.store.looks().hold(Look::Read, &fx.tree)).await;
    assert!(second.is_err(), "a second read of the directory may start beside the readers");
}

#[tokio::test]
async fn a_start_has_only_the_time_its_caller_has_left() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let (turns, _) = turns(fx.config(caps(Duration::from_secs(8))).await);
    assert!(turns.begin_within("s", &fx.roots(), Duration::ZERO).await.is_err());
    turns.begin_within("s", &fx.roots(), Duration::from_secs(30)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_an_earlier_call_still_reads_is_not_read_again() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let (turns, _) = turns(fx.config(caps(Duration::from_millis(300))).await);
    let turns = Arc::new(turns);
    // A long read of a directory holds up neither its search nor its naming.
    let out = turns.store.looks().hold(Look::Read, &fx.tree).await.unwrap();
    turns.nested_repositories(&fx.tree, NestedBounds::default()).await.unwrap();
    drop(out);
    // As a call on a hung mount: it holds its kind of turn on the directory and does not return.
    let out = turns.store.looks().hold(Look::Search, &fx.tree).await.unwrap();
    assert!(turns.nested_repositories(&fx.tree, NestedBounds::default()).await.is_err());
    drop(out);
    // Each in a directory of its own, as one that used a cap is left alone for a while.
    for (look, name) in [(Look::Name, "named"), (Look::Read, "read")] {
        let tree = fx.temp.0.join(name);
        write(&tree, "a", "1\n");
        let out = turns.store.looks().hold(look, &tree).await.unwrap();
        assert!(turns.begin("s", &[Root::single(&tree)]).await.is_err(), "{look:?}");
        drop(out);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_that_cannot_be_listed_is_not_recorded() {
    let fx = Fixture::new();
    let parent = &fx.temp.0;
    write(&fx.tree, "a", "1\n");
    write(&fx.home, "f", "1\n");
    write(parent, "stash/token", "1\n");
    symlink("../stash", fx.home.join(".some-app")).unwrap();
    let (turns, _) = fx.turns().await;
    let roots = [Root { label: "parent".into(), path: parent.clone() }, Root { label: "tree".into(), path: fx.tree.clone() }];
    let listed = turns.begin("s", &roots[..1]).await.unwrap();
    // Its names can be opened and not listed, when the turn ends and when one starts.
    chmod(&fx.home, 0o111);
    write(parent, "stash/token", "2\n");
    let ended = turns.end("s", "t", Some(&listed)).await;
    let started = turns.begin("s", &roots).await;
    let left: Vec<String> = started.iter().flat_map(|id| turns.left_out(id)).map(|left| left.label).collect();
    let searched = turns.nested_repositories(parent, NestedBounds::default()).await;
    chmod(&fx.home, 0o755);
    assert!(files(&ended).is_empty(), "{:?}", files(&ended));
    assert_eq!(left, ["parent"]);
    assert!(searched.is_err());
    // A home that is not there has no links.
    std::fs::remove_dir_all(&fx.home).unwrap();
    turns.begin("s", &roots[..1]).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_that_is_not_named_leaves_the_others_their_time() {
    let fx = Fixture::new();
    let unnamed = fx.temp.0.join("unnamed");
    write(&unnamed, "f", "1\n");
    write(&fx.tree, "a", "1\n");
    let (turns, _) = turns(fx.config(caps(Duration::from_secs(4))).await);
    // As a call on a hung mount that has the turn to name it.
    let out = turns.store.looks().hold(Look::Name, &unnamed).await.unwrap();
    let roots = [Root { label: "unnamed".into(), path: unnamed }, Root { label: "tree".into(), path: fx.tree.clone() }];
    let id = turns.begin("s", &roots).await.unwrap();
    drop(out);
    assert_eq!(turns.left_out(&id).iter().map(|left| left.label.as_str()).collect::<Vec<_>>(), ["unnamed"]);
}
