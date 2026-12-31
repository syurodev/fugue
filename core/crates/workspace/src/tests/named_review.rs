//! What the review bot found in the search for a named file (FUG-710).

use std::cell::Cell;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, Ordering};

use unicode_normalization::UnicodeNormalization;

use super::*;

#[test]
fn a_search_that_is_stopped_looks_into_no_further_folder_for_a_repository() {
    let mut case = Case::new();
    for name in ["one", "two", "three"] {
        case.repository(name, ".gitignore");
    }
    case.folders = vec!["nowhere".to_owned()];
    let (stop, calls) = (AtomicBool::new(false), Cell::new(0));
    // The first call is of the folder itself, the second of the first entry of the root.
    let expired = || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            stop.store(true, Ordering::Relaxed);
        }
        false
    };
    let named = NamedFile { root: "repo", name: NAME, folders: &case.folders };
    case.fx.service.named_in_folders(&case.workspace, &named, &expired, &stop);
    assert_eq!(calls.get(), 2);
}

#[test]
fn a_root_that_cannot_be_listed_says_the_search_did_not_finish() {
    let case = Case::new();
    std::fs::set_permissions(&case.root, Permissions::from_mode(0o100)).unwrap();
    // The administrator lists any folder: nothing to show then.
    if std::fs::read_dir(&case.root).is_ok() {
        std::fs::set_permissions(&case.root, Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let (repositories, dropped) = case.fx.service.repositories(&case.workspace, "repo", &|| false);
    std::fs::set_permissions(&case.root, Permissions::from_mode(0o755)).unwrap();
    assert!(repositories.is_empty() && dropped);
}

#[test]
fn a_name_in_an_excluded_folder_is_found_however_its_letters_are_composed() {
    let mut case = Case::new();
    std::fs::write(case.root.join(".gitignore"), "kept/\n").unwrap();
    let stored: String = "kept/caf\u{e9}.md".nfd().collect();
    write(&case.root, &stored);
    case.folders = vec!["kept".to_owned()];
    assert_eq!(case.find("caf\u{e9}.md").len(), 1);
}

#[test]
fn an_absolute_folder_is_that_place_and_no_other_with_its_parts() {
    let folders = ["/docs".to_owned()];
    let folders = Folders::new(folders.iter(), "plan.md", "/home/someone");
    assert_eq!(folders.rank("repo/docs/plan.md", "/workspace/docs/plan.md").0, 0);
    assert_eq!(folders.rank("x", "/docs/plan.md").0, 2);
    assert_eq!(folders.rank("x", "/docs/sub/plan.md").0, 1);
}

#[test]
fn a_walk_that_stopped_at_its_depth_says_the_list_was_cut() {
    let case = Case::new();
    write(&case.root, &format!("{}plan.md", "d/".repeat(70)));
    let (found, cut) = case.index.ending_in(&case.fx.service, &case.workspace, "plan.md", &AtomicBool::new(false));
    assert!(found.is_empty() && cut);
}
