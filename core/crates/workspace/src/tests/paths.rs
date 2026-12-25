//! Resolution over random trees of directories and links: what resolves is inside the root.

use std::path::{Path, PathBuf};

use proptest::prelude::*;

use super::TempDir;
use crate::fsys;

const NAMES: [&str; 4] = ["a", "b", "c", "é"];

fn name() -> impl Strategy<Value = &'static str> {
    prop::sample::select(NAMES.to_vec())
}

fn part() -> impl Strategy<Value = String> {
    prop_oneof![5 => name().prop_map(str::to_owned), 1 => Just("..".to_owned()), 1 => Just(".".to_owned())]
}

fn path() -> impl Strategy<Value = String> {
    prop::collection::vec(part(), 1..5).prop_map(|parts| parts.join("/"))
}

#[derive(Debug, Clone)]
enum Entry {
    Dir(String),
    File(String),
    /// A link; an absolute target is taken below the temporary directory or the root.
    Link(String, String, u8),
}

fn entry() -> impl Strategy<Value = Entry> {
    let at = || prop::collection::vec(name(), 1..4).prop_map(|parts| parts.join("/"));
    prop_oneof![
        at().prop_map(Entry::Dir),
        at().prop_map(Entry::File),
        (at(), path(), 0u8..3).prop_map(|(at, target, kind)| Entry::Link(at, target, kind)),
    ]
}

fn build(root: &Path, outside: &Path, entries: &[Entry]) {
    for entry in entries {
        // Nothing is made through a link made before: that could write outside the temporary
        // directory.
        let (Entry::Dir(at) | Entry::File(at) | Entry::Link(at, ..)) = entry;
        if Path::new(at).ancestors().skip(1).any(|above| root.join(above).is_symlink()) {
            continue;
        }
        // A name that is taken or lies below a file is left out.
        match entry {
            Entry::Dir(at) => drop(std::fs::create_dir_all(root.join(at))),
            // Never through a link: that could write anywhere.
            Entry::File(at) => {
                drop(std::fs::File::create_new(root.join(at)).and_then(|mut file| std::io::Write::write_all(&mut file, b"in")))
            }
            Entry::Link(at, target, kind) => {
                let target: PathBuf = match kind {
                    0 => PathBuf::from(target),
                    1 => root.join(target),
                    _ => outside.join(target),
                };
                drop(std::os::unix::fs::symlink(target, root.join(at)));
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn what_resolves_is_inside_the_root(entries in prop::collection::vec(entry(), 0..12), request in path()) {
        let tmp = TempDir::new();
        // Deeper than any `..` chain of the generator, so that nothing is made outside.
        let root = tmp.dir("1/2/3/4/root");
        let outside = tmp.dir("1/2/3/4/outside");
        for name in NAMES {
            tmp.file(&format!("1/2/3/4/outside/{name}"), "out");
        }
        build(&root, &outside, &entries);
        let Some(names) = fsys::clean_relative(&request) else {
            return Ok(());
        };
        let Ok(place) = fsys::walk(&root, names) else {
            return Ok(());
        };
        if place.stat.is_none() {
            return Ok(());
        }
        let resolved = root.join(place.relative());
        prop_assert!(resolved.starts_with(&root));
        if let Ok((mut file, _)) = place.open_regular() {
            prop_assert_eq!(fsys::read_up_to(&mut file, 8).unwrap(), b"in".to_vec());
        }
        prop_assert_eq!(&std::fs::canonicalize(&resolved).unwrap(), &resolved);
    }
}
