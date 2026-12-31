use super::*;

fn found(paths: &[(&str, &str)]) -> Vec<FoundPath> {
    paths.iter().map(|(root, path)| FoundPath { root_name: (*root).into(), path: (*path).into() }).collect()
}

fn distinct(paths: &[(&str, &str)]) -> Vec<String> {
    let labels = labels(&found(paths));
    assert!(!alike(&labels).contains(&true), "two rows read alike: {labels:?}");
    assert!(labels.iter().all(|label| label.chars().count() <= LABEL), "too wide: {labels:?}");
    assert!(labels.iter().all(|label| !label.starts_with("//")), "{labels:?}");
    labels
}

#[test]
fn a_row_says_the_folder_of_its_file_and_a_long_one_keeps_both_ends() {
    let long = "some-service/docs/very/long/way/plans/2026-12-31-example.md";
    let labels = distinct(&[("repo", "other-service/docs/plans/a.md"), ("repo", long), ("repo", "a.md"), ("", "b.md")]);
    assert_eq!(labels, ["other-service/docs/plans", "some-ser…ry/long/way/plans", "repo/", "./"]);
}

#[test]
fn folders_that_read_alike_are_told_apart_by_their_root() {
    assert_eq!(distinct(&[("web", "docs/a.md"), ("api", "docs/a.md")]), ["web/docs", "api/docs"]);
}

#[test]
fn long_folders_that_differ_in_the_middle_or_at_the_start_never_read_alike() {
    let middle = ["some-service/one-long-folder-name/and/more/plans/a.md", "some-service/two-long-folder-name/and/more/plans/a.md"];
    let shown = distinct(&[("repo", middle[0]), ("repo", middle[1])]);
    assert!(shown[0].contains("one") && shown[1].contains("two"), "the difference is not shown: {shown:?}");
    let start = ["aaaaaaaaaaaa-one/the/same/long/way/down/plans/a.md", "aaaaaaaaaaaa-two/the/same/long/way/down/plans/a.md"];
    distinct(&[("repo", start[0]), ("repo", start[1])]);
    // Even two rows of one file.
    distinct(&[("repo", "a/b.md"), ("repo", "a/b.md")]);
}
