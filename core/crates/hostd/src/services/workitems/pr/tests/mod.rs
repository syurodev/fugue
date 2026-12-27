//! The cases of `pr_reader_test.go` for the parser and the branch names.

use serde_json::json;

use super::*;

fn check(conclusion: &str, status: &str) -> serde_json::Value {
    json!({"__typename": "CheckRun", "conclusion": conclusion, "status": status})
}

fn one(rollup: serde_json::Value) -> Ci {
    let listed = json!([{"number": 1, "url": "https://github.com/o/r/pull/1", "statusCheckRollup": rollup}]);
    parse_list(listed.to_string().as_bytes()).unwrap()[0].ci
}

#[test]
fn the_checks_come_to_one_answer() {
    let success = check("SUCCESS", "COMPLETED");
    let pending = check("", "IN_PROGRESS");
    for (rollup, expected) in [
        (json!(null), Ci::None),
        (json!([]), Ci::None),
        (json!([success, check("skipped", ""), check("NEUTRAL", "COMPLETED")]), Ci::Success),
        (json!([success, pending]), Ci::Pending),
        (json!([check("SUCCESS", "QUEUED")]), Ci::Pending),
        (json!([pending, check("FAILURE", "COMPLETED")]), Ci::Failure),
        (json!([check("TIMED_OUT", "COMPLETED")]), Ci::Failure),
        (json!([{"__typename": "StatusContext", "state": "SUCCESS"}]), Ci::Success),
        (json!([{"state": "ERROR"}]), Ci::Failure),
        (json!([{"state": "EXPECTED"}]), Ci::Pending),
    ] {
        assert_eq!(one(rollup.clone()), expected, "{rollup}");
    }
}

#[test]
fn a_branch_name_that_is_not_one_is_refused() {
    for name in ["", "-evil", "feat..main", "feat\n--exec", "feat branch", "feat~1", "feat.lock", "/a", "a/", "a//b", ".a", "a@{1}"] {
        assert!(!valid_branch(name), "{name:?}");
    }
    assert!(!valid_branch(&"a".repeat(256)));
    assert!(valid_branch("feat/ENG-42_x.y") && valid_branch(&"a".repeat(255)));
}

#[test]
fn an_address_names_its_request_or_the_request_is_left_out() {
    let listed = |url: &str| parse_list(json!([{"number": 7, "url": url}]).to_string().as_bytes()).unwrap();
    assert!(listed("https://github.com/o/r/pull/7")[0].repo == "o/r");
    assert!(listed("https://ghe.corp:8443/o-1/r.x/pull/7")[0].repo == "o-1/r.x");
    for url in [
        "",
        "http://github.com/o/r/pull/7",
        "javascript:alert(1)",
        "https://user@github.com/o/r/pull/7",
        "https://github.com/o/r/pull/8",
        "https://github.com/o/r/pull/7/files",
        "https://github.com/o/r/pull/7?x=1",
        "https://github.com/o/r/issues/7",
        "https://github.com/../r/pull/7",
        "https://github.com/o/r\u{202e}/pull/7",
        "https:///o/r/pull/7",
    ] {
        assert!(listed(url).is_empty(), "{url:?}");
    }
}

#[test]
fn every_field_is_bounded_and_checked() {
    let listed = json!([{
        "number": 1,
        "url": " https://github.com/o/r/pull/1 ",
        "title": "é".repeat(2000),
        "state": " MERGED ",
        "reviewDecision": "<script>",
        "headRefName": "-oops",
        "isDraft": true,
        "updatedAt": "2026-01-02T03:04:05+07:00",
        "unknown": {"deep": 1},
    }, {"number": 0, "url": "https://github.com/o/r/pull/0"}, {"number": null}]);
    let prs = parse_list(listed.to_string().as_bytes()).unwrap();
    assert_eq!(prs.len(), 1);
    let pr = &prs[0];
    assert_eq!((pr.title.len(), pr.state.as_str(), pr.review.as_str(), pr.head.as_str(), pr.draft), (1024, "merged", "", "", true));
    assert_eq!(pr.updated_at, Some(UNIX_EPOCH + Duration::from_secs(1_767_297_845)));

    let many: Vec<_> = (1..=150).map(|n| json!({"number": n, "url": format!("https://github.com/o/r/pull/{n}")})).collect();
    assert_eq!(parse_list(json!(many).to_string().as_bytes()).unwrap().len(), MAX_LISTED);
    for broken in ["{}", "[{", "[{\"number\":\"1\"}]", ""] {
        assert!(parse_list(broken.as_bytes()).is_none(), "{broken}");
    }
}
