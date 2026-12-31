use super::*;

fn found(paths: &[(&str, &str)]) -> Vec<FoundPath> {
    paths.iter().map(|(root, path)| FoundPath { root_name: (*root).into(), path: (*path).into() }).collect()
}

#[test]
fn a_row_says_the_folder_of_its_file_and_a_long_one_keeps_both_ends() {
    let long = "some-service/docs/very/long/way/plans/2026-12-31-example.md";
    let labels = labels(&found(&[("repo", "other-service/docs/plans/a.md"), ("repo", long), ("repo", "a.md")]));
    assert_eq!(labels, ["other-service/docs/plans", "some-ser…ry/long/way/plans", "repo/"]);
    assert!(labels.iter().all(|label| label.chars().count() <= LABEL));
}

#[test]
fn folders_that_would_read_alike_are_said_whole_with_their_root() {
    let paths = [("web", "docs/a.md"), ("api", "docs/a.md")];
    assert_eq!(labels(&found(&paths)), ["web/docs", "api/docs"]);
}
