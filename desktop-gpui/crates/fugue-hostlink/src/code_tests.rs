use super::*;
use crate::pb::workspace::LocalFileLink;

fn answer(kind: &str) -> ReadLocalFileResponse {
    ReadLocalFileResponse { kind: kind.to_owned(), ..Default::default() }
}

#[test]
fn each_kind_of_answer_is_told_apart_and_only_open_may_open() {
    for (kind, body) in [
        ("unchanged", FileBody::Unchanged),
        ("binary", FileBody::Binary),
        ("too_large", FileBody::TooLarge),
        ("directory", FileBody::Directory),
        ("no_permission", FileBody::NoPermission),
    ] {
        assert!(FileRead::from_answer(answer(kind)).unwrap().body == body, "{kind}");
    }
    assert!(FileRead::from_answer(answer("link")).is_err());
    for (action, may) in [("open", true), ("reveal", false), ("", false), ("OPEN", false)] {
        let read = FileRead::from_answer(ReadLocalFileResponse { open_action: action.to_owned(), ..answer("binary") }).unwrap();
        assert_eq!(read.may_open, may, "{action}");
    }
    let huge = ReadLocalFileResponse { content: "a".repeat(MAX_CODE_TEXT_BYTES + 1), ..answer("text") };
    assert!(FileRead::from_answer(huge).is_err());
}

#[test]
fn an_answer_with_no_usable_verdict_refuses_the_link() {
    let verdict = |link: Option<LocalFileLink>| LinkVerdict::from_answer(ReadLocalFileResponse { link, ..answer("link") });
    let link = |kind: &str| LocalFileLink { kind: kind.to_owned(), ..Default::default() };
    let refused = LinkVerdict::Refused(NO_VERDICT.to_owned());
    for link in [None, Some(link("web")), Some(link("file")), Some(link("new-kind")), Some(link("refused"))] {
        assert!(verdict(link) == refused);
    }
    let file = LocalFileLink { path: "/a".to_owned(), line: 3, ..link("file") };
    assert!(verdict(Some(file)) == LinkVerdict::File { path: "/a".to_owned(), line: Some(3), line_end: None });
    assert!(verdict(Some(link("anchor"))) == LinkVerdict::Anchor);
}

#[test]
fn no_path_is_printed() {
    let at = FileAt { workspace_id: "w".into(), root: "secret".into(), path: "secret".into() };
    let file = LinkVerdict::File { path: "secret".into(), line: None, line_end: None };
    assert!(!format!("{at:?}{file:?}").contains("secret"));
}

#[test]
fn a_set_the_host_took_only_part_of_is_not_in_place() {
    assert!(all_watched(1, 1).is_ok() && all_watched(0, 0).is_ok());
    assert!(all_watched(1, 0).is_err() && all_watched(0, -1).is_err());
}
