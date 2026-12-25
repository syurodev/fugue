//! Cgroup walks over a tree that answers what a kernel can and a directory cannot.

use std::io;
use std::path::{Path, PathBuf};

use rustix::io::Errno;

use crate::cgroup::open_matches;
use crate::cgroup_walk::{find_unit, list_procs, Tree};

#[derive(Default)]
struct Fake {
    dirs: Vec<(&'static str, Result<Vec<&'static str>, Errno>)>,
    procs: Vec<(&'static str, Result<&'static str, Errno>)>,
}

fn answer<T: Clone>(table: &[(&'static str, Result<T, Errno>)], at: &Path) -> io::Result<T> {
    let found = table.iter().find(|(path, _)| Path::new(path) == at);
    found.map_or(Err(Errno::NOENT), |(_, result)| result.clone()).map_err(Into::into)
}

impl Tree for Fake {
    fn dirs(&self, at: &Path) -> io::Result<Vec<String>> {
        let names = answer(&self.dirs, at)?;
        Ok(names.into_iter().map(str::to_owned).collect())
    }
    fn procs(&self, at: &Path) -> io::Result<String> {
        answer(&self.procs, at).map(str::to_owned)
    }
}

fn found(dirs: Vec<(&'static str, Result<Vec<&'static str>, Errno>)>) -> (Vec<PathBuf>, bool) {
    find_unit(&Fake { dirs, ..Fake::default() }, "u")
}

#[test]
fn a_search_is_complete_only_when_every_directory_was_read() {
    let nothing: Vec<PathBuf> = Vec::new();
    assert_eq!(found(vec![("", Ok(vec!["a"])), ("a", Ok(vec![]))]), (nothing.clone(), true));
    assert_eq!(found(vec![("", Ok(vec!["a"])), ("a", Err(Errno::ACCESS))]), (nothing.clone(), false));
    // Removed during the walk, so it held nothing.
    for gone in [Errno::NOENT, Errno::NODEV] {
        assert_eq!(found(vec![("", Ok(vec!["a"])), ("a", Err(gone))]), (nothing.clone(), true));
    }
    assert_eq!(found(vec![("", Err(Errno::NOENT))]), (nothing, false));
}

#[test]
fn a_listing_keeps_what_it_read_and_says_what_it_did_not() {
    let tree = |child: Result<&'static str, Errno>| Fake {
        dirs: vec![("", Ok(vec!["c"])), ("c", Ok(vec![]))],
        procs: vec![("", Ok("7\n")), ("c", child)],
    };
    assert_eq!(list_procs(&tree(Ok("8\n"))), (vec![7, 8], None));
    // A threaded child and a removed one add nothing and are no failure.
    for quiet in [Errno::OPNOTSUPP, Errno::NOENT, Errno::NODEV] {
        assert_eq!(list_procs(&tree(Err(quiet))), (vec![7], None), "{quiet:?}");
    }
    for failed in [Err(Errno::ACCESS), Ok("x\n")] {
        let (pids, unread) = list_procs(&tree(failed));
        assert_eq!(pids, [7]);
        assert!(unread.is_some());
    }
    let root = Fake { dirs: vec![("", Ok(vec![]))], procs: vec![("", Err(Errno::OPNOTSUPP))] };
    assert!(list_procs(&root).1.is_some(), "nothing above the root lists its members");
}

/// systemd removes an emptied scope at any moment, also between the walk and the open.
#[test]
fn a_scope_removed_after_the_walk_does_not_make_the_search_incomplete() {
    let matches = [PathBuf::from("a")];
    for gone in [Errno::NOENT, Errno::NODEV] {
        assert_eq!(open_matches::<()>(&matches, |_| Err(gone.into())), (vec![], true), "{gone:?}");
    }
    assert_eq!(open_matches::<()>(&matches, |_| Err(Errno::ACCESS.into())), (vec![], false));
    assert_eq!(open_matches(&matches, |_| Ok(1)), (vec![1], true));
}
