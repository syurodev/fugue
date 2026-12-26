//! What the watcher is told and what it watches.

use std::fs;

use notify::event::{CreateKind, Flag, RemoveKind};

use super::*;

fn listening(files: &[&str], directories: &[&str]) -> Signal {
    let signal = Signal::default();
    let paths = |of: &[&str]| of.iter().map(PathBuf::from).collect();
    signal.listen_for(paths(files), paths(directories));
    signal
}

fn event(kind: EventKind, path: &str) -> notify::Result<notify::Event> {
    Ok(notify::Event::new(kind).add_path(path.into()))
}

#[test]
fn reading_wakes_nothing_and_lost_notifications_are_remembered() {
    let signal = listening(&["/d/a"], &["/d"]);
    let access = |kind| event(EventKind::Access(kind), "/d/a");
    // Looking at a file opens it: heeding that would look for ever.
    signal.record(access(AccessKind::Open(AccessMode::Any)));
    assert!(signal.take().is_empty());
    signal.record(access(AccessKind::Close(AccessMode::Write)));
    let pending = signal.take();
    assert_eq!((pending.files.len(), pending.changed.len(), pending.lost), (1, 1, false));

    for failure in [Ok(notify::Event::new(EventKind::Other).set_flag(Flag::Rescan)), Err(notify::Error::generic("gone"))] {
        signal.record(failure);
        assert!(signal.take().lost);
    }
}

#[test]
fn a_storm_of_changes_elsewhere_is_not_a_loss_and_keeps_nothing() {
    let signal = listening(&["/d/a"], &["/d"]);
    for at in 0..5000 {
        signal.record(event(EventKind::Create(CreateKind::File), &format!("/d/{at}")));
        signal.record(event(EventKind::Create(CreateKind::File), &format!("/other/{at}")));
    }
    let pending = signal.take();
    assert!(!pending.lost && pending.files.is_empty() && pending.replaced.is_empty());
    // The directory is known to have changed, once: its file lists are dropped.
    assert_eq!(pending.changed.into_iter().collect::<Vec<_>>(), [PathBuf::from("/d")]);
}

#[test]
fn a_directory_that_was_removed_is_watched_again_though_it_looks_the_same() {
    let dir = std::env::temp_dir().join(format!("fugue-hostd-notice-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let signal = Arc::new(listening(&[], &[]));
    signal.listen_for(HashSet::new(), HashSet::from([dir.clone()]));
    let wanted = HashMap::from([(dir.clone(), identity(&dir).unwrap())]);
    let mut watches = Watches::default();
    let places = Places::default();
    let mut follow = |wanted: &_, dead: &_| watches.follow(wanted, dead, &signal, &places, &|| {});
    assert!(!follow(&wanted, &HashSet::new()).is_empty());
    assert!(follow(&wanted, &HashSet::new()).is_empty());

    signal.record(event(EventKind::Remove(RemoveKind::Folder), dir.to_str().unwrap()));
    let dead = signal.take().replaced;
    // The same identity, as a directory made again may have.
    assert!(!follow(&wanted, &dead).is_empty());

    // Another identity is another directory, whatever was reported.
    let other = HashMap::from([(dir.clone(), (0, 0))]);
    assert!(!follow(&other, &HashSet::new()).is_empty());
    assert_eq!(watches.watched(), HashSet::from([dir.clone()]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_watchers_are_bounded_and_one_given_up_makes_room() {
    let dir = std::env::temp_dir().join(format!("fugue-hostd-notice-places-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let signal = Arc::new(Signal::default());
    let wanted = HashMap::from([(dir.clone(), identity(&dir).unwrap())]);
    let places = Places::of(1);
    let follow = |watches: &mut Watches, wanted: &_| watches.follow(wanted, &HashSet::new(), &signal, &places, &|| {});
    let (mut first, mut second) = (Watches::default(), Watches::default());
    assert_eq!(follow(&mut first, &wanted).len(), 1);
    assert!(follow(&mut second, &wanted).is_empty() && !second.has_watcher());
    follow(&mut first, &HashMap::new());
    assert_eq!(follow(&mut second, &wanted).len(), 1);
    let _ = fs::remove_dir_all(&dir);
}
