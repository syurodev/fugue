use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::*;
use crate::tests::Fixture;

const NAME: &str = "2026-12-31-example.md";

fn write(root: &Path, path: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, "x").unwrap();
}

struct Case {
    fx: Fixture,
    root: PathBuf,
    workspace: Workspace,
    folders: Vec<String>,
    touched: Vec<String>,
}

impl Case {
    fn new() -> Self {
        let fx = Fixture::new();
        let (root, workspace) = fx.workspace();
        Self { fx, root, workspace, folders: Vec::new(), touched: Vec::new() }
    }

    /// An inner repository that ignores its `docs` in the given file.
    fn repository(&self, name: &str, ignore: &str) {
        write(&self.root, &format!("{name}/.git/HEAD"));
        let file = self.root.join(name).join(ignore);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "docs/\n").unwrap();
    }

    fn find_until(&self, name: &str, expired: &dyn Fn() -> bool) -> Vec<String> {
        let named = NamedFile { root: "repo", name, folders: &self.folders, touched: &self.touched };
        let found = self.fx.service.find_named(&self.workspace, &FileIndex::new(), &named, expired, &AtomicBool::new(false));
        found.into_iter().map(|file| file.path).collect()
    }

    fn find(&self, name: &str) -> Vec<String> {
        self.find_until(name, &|| false)
    }
}

#[test]
fn a_path_as_written_from_the_root_wins() {
    let mut case = Case::new();
    write(&case.root, NAME);
    write(&case.root, &format!("other/{NAME}"));
    case.folders = vec!["other".to_owned()];
    assert_eq!(case.find(NAME), [NAME]);
}

#[test]
fn a_name_is_found_in_a_folder_the_message_names_though_its_repository_ignores_it() {
    for ignore in [".gitignore", ".git/info/exclude"] {
        let mut case = Case::new();
        case.repository("some-service", ignore);
        write(&case.root, &format!("some-service/docs/plans/{NAME}"));
        write(&case.root, &format!("elsewhere/{NAME}"));
        case.folders = vec!["some-service/docs/plans".to_owned()];
        assert_eq!(case.find(NAME), [format!("some-service/docs/plans/{NAME}")], "{ignore}");
    }
}

#[test]
fn a_file_the_session_worked_on_is_found_by_whole_parts() {
    let mut case = Case::new();
    case.repository("some-service", ".gitignore");
    write(&case.root, &format!("some-service/docs/plans/{NAME}"));
    write(&case.root, &format!("some-service/docs/old-{NAME}"));
    let whole = case.root.join(format!("some-service/docs/plans/{NAME}"));
    case.touched = vec![format!("some-service/docs/old-{NAME}"), whole.to_string_lossy().into_owned()];
    assert_eq!(case.find(NAME), [format!("some-service/docs/plans/{NAME}")]);
    // A record of a turn counts from the repository it was taken in.
    case.touched = vec![format!("docs/plans/{NAME}")];
    assert_eq!(case.find(NAME), [format!("some-service/docs/plans/{NAME}")]);
}

#[test]
fn the_index_reads_nested_repositories_and_gives_every_match_by_whole_parts() {
    let case = Case::new();
    case.repository("a", ".gitignore");
    write(&case.root, &format!("a/src/{NAME}"));
    write(&case.root, &format!("b/deep/er/{NAME}"));
    write(&case.root, &format!("c/old-{NAME}"));
    assert_eq!(case.find(NAME), [format!("a/src/{NAME}"), format!("b/deep/er/{NAME}")]);
    assert_eq!(case.find(&format!("er/{NAME}")), [format!("b/deep/er/{NAME}")]);
    assert!(case.find(&format!("r/{NAME}")).is_empty());
}

#[test]
fn an_ignored_file_is_found_below_a_repository_of_the_root() {
    let mut case = Case::new();
    case.repository("some-service", ".gitignore");
    write(&case.root, &format!("some-service/docs/plans/{NAME}"));
    // Not a repository: not looked into.
    write(&case.root, ".gitignore");
    assert_eq!(case.find(&format!("docs/plans/{NAME}")), [format!("some-service/docs/plans/{NAME}")]);
    // A folder of the message counted from the repository.
    case.folders = vec!["docs/plans".to_owned()];
    assert_eq!(case.find(NAME), [format!("some-service/docs/plans/{NAME}")]);
    std::fs::remove_dir_all(case.root.join("some-service/.git")).unwrap();
    std::fs::write(case.root.join(".gitignore"), "some-service/\n").unwrap();
    assert!(case.find(NAME).is_empty());
}

#[test]
fn no_more_folders_files_or_records_than_the_caps_are_looked_at() {
    let mut case = Case::new();
    std::fs::write(case.root.join(".gitignore"), "hidden*/\n").unwrap();
    for n in 0..=NAMED_FOUND {
        write(&case.root, &format!("hidden{n}/{NAME}"));
    }
    case.folders = (0..=NAMED_FOLDERS).map(|n| format!("missing{n}")).collect();
    case.folders[NAMED_FOLDERS] = "hidden0".to_owned();
    assert!(case.find(NAME).is_empty(), "a folder past the cap was looked in");
    case.folders.clear();
    case.touched = vec![format!("missing/{NAME}"); NAMED_TOUCHED];
    case.touched.push(format!("hidden0/{NAME}"));
    assert!(case.find(NAME).is_empty(), "a record past the cap was looked at");
    case.touched = (0..=NAMED_FOUND).map(|n| format!("hidden{n}/{NAME}")).collect();
    assert_eq!(case.find(NAME).len(), NAMED_FOUND);
}

#[test]
fn the_search_ends_when_its_time_is_over() {
    let mut case = Case::new();
    write(&case.root, &format!("docs/{NAME}"));
    case.folders = vec!["docs".to_owned()];
    assert!(case.find_until(NAME, &|| true).is_empty());
    let looks = Cell::new(0);
    let after_one = || looks.replace(looks.get() + 1) > 0;
    assert!(case.find_until(NAME, &after_one).is_empty());
}

#[test]
fn a_name_or_folder_that_leads_out_of_the_root_finds_nothing() {
    let mut case = Case::new();
    let outside = case.fx.tmp.dir("outside");
    write(&outside, NAME);
    std::fs::create_dir_all(case.root.join("in")).unwrap();
    std::os::unix::fs::symlink(&outside, case.root.join("out")).unwrap();
    case.folders = vec!["out".to_owned(), "../outside".to_owned()];
    assert!(case.find(NAME).is_empty());
    assert!(case.find(&format!("in/../../outside/{NAME}")).is_empty());
}

#[test]
fn a_folder_of_that_name_is_not_offered() {
    let mut case = Case::new();
    write(&case.root, &format!("docs/{NAME}/inside"));
    case.folders = vec!["docs".to_owned()];
    assert!(case.find(NAME).is_empty());
}

#[test]
fn a_name_that_climbs_is_not_joined_to_a_folder() {
    let mut case = Case::new();
    write(&case.root, &format!("some-service/{NAME}"));
    write(&case.root, "some-service/docs/inside");
    case.folders = vec!["some-service/docs".to_owned()];
    assert!(case.find(&format!("../{NAME}")).is_empty());
}
