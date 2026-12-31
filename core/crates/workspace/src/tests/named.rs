use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::*;
use crate::files::rank::{ends_with_parts, Folders};
use crate::tests::{spec, Fixture};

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
    index: FileIndex,
    folders: Vec<String>,
    touched: Vec<String>,
}

impl Case {
    fn new() -> Self {
        let fx = Fixture::new();
        let (root, workspace) = fx.workspace();
        Self { fx, root, workspace, index: FileIndex::new(), folders: Vec::new(), touched: Vec::new() }
    }

    /// An inner repository that ignores its `docs` in the given file.
    fn repository(&self, name: &str, ignore: &str) {
        write(&self.root, &format!("{name}/.git/HEAD"));
        let file = self.root.join(name).join(ignore);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "docs/\n").unwrap();
    }

    /// The steps in the host's order.
    fn hits(&self, name: &str, expired: &dyn Fn() -> bool) -> NamedHits {
        if let Some(file) = self.fx.service.named_as_written(&self.workspace, "repo", name) {
            return NamedHits { files: vec![file], ..NamedHits::default() };
        }
        let named = NamedFile { root: "repo", name, folders: &self.folders };
        let stop = AtomicBool::new(false);
        let hits = self.fx.service.named_in_folders(&self.workspace, &named, expired, &stop);
        if !hits.files.is_empty() {
            return hits;
        }
        self.fx.service.named_elsewhere(&self.workspace, &self.index, &named, &self.touched, expired, &stop)
    }

    fn find(&self, name: &str) -> Vec<String> {
        self.hits(name, &|| false).files.into_iter().map(|file| file.path).collect()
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
    case.touched = (0..NAMED_FOUND).map(|n| format!("hidden{n}/{NAME}")).collect();
    let all = case.hits(NAME, &|| false);
    assert_eq!((all.files.len(), all.cut), (NAMED_FOUND, false));
    case.touched.push(format!("hidden{NAMED_FOUND}/{NAME}"));
    let more = case.hits(NAME, &|| false);
    assert_eq!((more.files.len(), more.cut), (NAMED_FOUND, true));
}

#[test]
fn no_more_folders_of_the_root_than_the_cap_are_looked_at_for_a_repository() {
    let case = Case::new();
    for n in 0..=REPOSITORIES {
        write(&case.root, &format!("r{n:03}/.git/HEAD"));
    }
    std::fs::write(case.root.join(".gitignore"), "kept/\n").unwrap();
    write(&case.root, &format!("r{REPOSITORIES:03}/kept/{NAME}"));
    let hits = case.hits(&format!("kept/{NAME}"), &|| false);
    assert!(hits.files.is_empty() && hits.unfinished, "a repository was left out without a word");
    write(&case.root, &format!("r000/kept/{NAME}"));
    assert_eq!(case.find(&format!("kept/{NAME}")), [format!("r000/kept/{NAME}")]);
}

#[test]
fn only_repositories_count_towards_the_cap() {
    let case = Case::new();
    for n in 0..REPOSITORIES {
        write(&case.root, &format!("a{n:03}/plain"));
    }
    write(&case.root, "zz/.git/HEAD");
    std::fs::write(case.root.join(".gitignore"), "kept/\n").unwrap();
    write(&case.root, &format!("zz/kept/{NAME}"));
    let hits = case.hits(&format!("kept/{NAME}"), &|| false);
    assert_eq!((hits.files.len(), hits.unfinished), (1, false));
}

#[test]
fn a_file_in_a_named_folder_is_offered_beside_one_the_session_worked_on() {
    let mut case = Case::new();
    write(&case.root, "a/plan.md");
    write(&case.root, "x/y/docs/sub/plan.md");
    case.folders = vec!["docs".to_owned()];
    case.touched = vec!["a/plan.md".to_owned()];
    let hits = case.hits("plan.md", &|| false);
    assert_eq!(case.find("plan.md"), ["x/y/docs/sub/plan.md", "a/plan.md"]);
    assert!(!hits.unsure && !hits.cut);
    // The cap holds over both, and the named folder's file stays.
    for n in 0..NAMED_FOUND {
        write(&case.root, &format!("t{n:02}/plan.md"));
    }
    case.touched = (0..NAMED_FOUND).map(|n| format!("t{n:02}/plan.md")).collect();
    case.index.clear();
    let hits = case.hits("plan.md", &|| false);
    assert_eq!((hits.files.len(), hits.cut, hits.files[0].path.as_str()), (NAMED_FOUND, true, "x/y/docs/sub/plan.md"));
}

#[test]
fn an_index_that_was_cut_says_the_search_did_not_finish() {
    let mut case = Case::new();
    write(&case.root, "a/one.md");
    write(&case.root, "b/two.md");
    case.index = FileIndex::with_max_files(1);
    assert!(case.hits("missing.md", &|| false).unfinished);
}

#[test]
fn the_folder_and_repository_steps_look_in_every_root_the_sessions_first() {
    let mut case = Case::new();
    let second = case.fx.tmp.dir("second");
    let specs = [spec("repo", &case.root, "rw"), spec("second", &second, "rw")];
    case.workspace = case.fx.service.create(&case.fx.db, "two", &specs).unwrap();
    write(&second, ".gitignore");
    std::fs::write(second.join(".gitignore"), "kept/\nsome-service/\n").unwrap();
    write(&second, &format!("kept/{NAME}"));
    write(&second, "some-service/.git/HEAD");
    write(&second, "some-service/docs/below.md");
    case.folders = vec!["kept".to_owned()];
    let found = case.hits(NAME, &|| false).files;
    assert_eq!(
        found.iter().map(|file| (file.root_name.as_str(), file.path.clone())).collect::<Vec<_>>(),
        [("second", format!("kept/{NAME}"))]
    );
    // Below a repository of the other root: under a named folder, and as written.
    case.folders = vec!["docs".to_owned()];
    assert_eq!(case.find("below.md"), ["some-service/docs/below.md"]);
    case.folders.clear();
    assert_eq!(case.find("docs/below.md"), ["some-service/docs/below.md"]);
    // The session's root wins when it has one.
    write(&case.root, &format!("kept/{NAME}"));
    case.folders = vec!["kept".to_owned()];
    let found = case.hits(NAME, &|| false).files;
    assert_eq!((found.len(), found[0].root_name.as_str()), (1, "repo"));
}

#[test]
fn a_search_out_of_time_says_so_and_keeps_what_the_index_holds() {
    let mut case = Case::new();
    write(&case.root, &format!("docs/{NAME}"));
    case.folders = vec!["docs".to_owned()];
    // The folder was not looked in, but the index is not held back by the clock.
    let hits = case.hits(NAME, &|| true);
    assert_eq!(hits.files.len(), 1);
    case.folders.clear();
    std::fs::write(case.root.join(".gitignore"), "docs/\n").unwrap();
    case.touched = vec![format!("docs/{NAME}")];
    case.index.clear();
    let looks = Cell::new(0);
    let after_none = || looks.replace(looks.get() + 1) == usize::MAX;
    assert_eq!(case.hits(NAME, &after_none).files.len(), 1);
    let hits = case.hits(NAME, &|| true);
    assert!(hits.files.is_empty() && hits.unfinished);
    case.touched.clear();
    assert!(!case.hits(NAME, &|| false).unfinished);
}

#[test]
fn the_folder_the_message_names_comes_before_a_namesake_elsewhere() {
    let mut case = Case::new();
    case.repository("repo-a", ".gitignore");
    case.repository("repo-b", ".gitignore");
    write(&case.root, "repo-a/plan.md");
    write(&case.root, "repo-b/docs/plan.md");
    case.folders = vec!["docs".to_owned()];
    case.touched = vec!["repo-a/plan.md".to_owned()];
    assert_eq!(case.find("plan.md"), ["repo-b/docs/plan.md"]);
}

#[test]
fn files_in_a_named_folder_lead_and_one_in_none_is_not_sure() {
    let mut case = Case::new();
    write(&case.root, "a/plan.md");
    write(&case.root, "x/y/docs/sub/plan.md");
    write(&case.root, "x/y/z/docs/plan.md");
    // Not where the folder and name join, so the index is asked.
    case.folders = vec!["docs".to_owned()];
    assert_eq!(case.find("plan.md"), ["x/y/z/docs/plan.md", "x/y/docs/sub/plan.md", "a/plan.md"]);
    assert!(!case.hits("plan.md", &|| false).unsure);
    case.folders = vec!["nowhere".to_owned()];
    case.touched = vec!["x/y/z/docs/plan.md".to_owned()];
    // What was worked on is in no named folder, so the index is asked too.
    let hits = case.hits("plan.md", &|| false);
    assert_eq!((hits.files.len(), hits.unsure), (3, true));
    assert_eq!(hits.files[0].path, "x/y/z/docs/plan.md");
    case.folders.clear();
    assert!(!case.hits("plan.md", &|| false).unsure);
    // Recorded paths are ranked too.
    case.folders = vec!["docs".to_owned()];
    case.touched = vec!["a/plan.md".to_owned(), "x/y/z/docs/plan.md".to_owned()];
    assert_eq!(case.find("plan.md"), ["x/y/z/docs/plan.md", "a/plan.md"]);
}

#[test]
fn a_file_beside_the_named_folder_leads_its_namesakes_and_is_not_cut() {
    let mut case = Case::new();
    for n in 0..50 {
        write(&case.root, &format!("svc-{n:02}/README.md"));
    }
    write(&case.root, "some-service/README.md");
    // One that shares less of the way.
    write(&case.root, "some-service-old/docs/README.md");
    case.folders = vec!["some-service/docs/plans".to_owned()];
    let hits = case.hits("README.md", &|| false);
    assert_eq!(hits.files.first().map(|file| file.path.as_str()), Some("some-service/README.md"));
    // It is in none of the named folders, so it is still offered and not opened.
    assert_eq!((hits.files.len(), hits.cut, hits.unsure), (NAMED_FOUND, true, true));
    // The folder written whole says the same.
    case.folders = vec![case.root.join("some-service/docs/plans").to_string_lossy().into_owned()];
    assert_eq!(case.find("README.md")[0], "some-service/README.md");
    // More of the way alike comes first.
    write(&case.root, "some-service/docs/README.md");
    case.index.clear();
    assert_eq!(case.find("README.md")[..2], ["some-service/docs/README.md", "some-service/README.md"]);
}

#[test]
fn a_search_gives_nothing_outside_the_roots() {
    let mut case = Case::new();
    let outside = case.fx.tmp.dir("outside");
    write(&outside, NAME);
    let outside_text = outside.to_string_lossy().into_owned();
    case.folders = vec![outside_text.clone()];
    case.touched = vec![format!("{outside_text}/{NAME}")];
    assert!(case.find(NAME).is_empty());
    // A folder written whole that lies in a root is one.
    write(&case.root, &format!("kept/{NAME}"));
    std::fs::write(case.root.join(".gitignore"), "kept/\n").unwrap();
    case.touched.clear();
    case.folders = vec![case.root.join("kept").to_string_lossy().into_owned()];
    assert_eq!(case.find(NAME), [format!("kept/{NAME}")]);
}

#[test]
fn a_whole_path_is_not_joined_below_a_repository() {
    let mut case = Case::new();
    case.repository("some-service", ".gitignore");
    let whole = case.fx.tmp.dir("elsewhere").to_string_lossy().into_owned();
    // The same parts below a repository are another file.
    write(&case.root, &format!("some-service{whole}/{NAME}"));
    std::fs::write(case.root.join(".gitignore"), "some-service/\n").unwrap();
    case.touched = vec![format!("{whole}/{NAME}")];
    case.folders = vec![whole];
    assert!(case.find(NAME).is_empty());
}

#[test]
fn two_names_of_one_file_are_one_row() {
    let mut case = Case::new();
    write(&case.root, &format!("a/{NAME}"));
    std::fs::create_dir_all(case.root.join("b")).unwrap();
    std::fs::hard_link(case.root.join("a").join(NAME), case.root.join("b").join(NAME)).unwrap();
    case.folders = vec!["a".to_owned(), "b".to_owned()];
    assert_eq!(case.find(NAME), [format!("a/{NAME}")]);
}

#[test]
fn a_name_composed_in_one_way_finds_one_composed_in_the_other() {
    let case = Case::new();
    let (nfc, nfd) = ("caf\u{e9}.md", "cafe\u{301}.md");
    assert!(ends_with_parts(&format!("docs/{nfd}"), nfc) && ends_with_parts(&format!("docs/{nfc}"), nfd));
    write(&case.root, &format!("docs/{nfd}"));
    assert_eq!(case.find(nfc), [format!("docs/{nfd}")]);
    let folders = ["e\u{301}te".to_owned()];
    let ranked = Folders::new(folders.iter(), nfc, "");
    assert_eq!(ranked.rank(&format!("repo/\u{e9}te/{nfd}"), "").0, 2);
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

#[path = "named_review.rs"]
mod review;
