//! Which calls may have created a pull request: what is then asked of GitHub.

use super::*;

const URL: &str = "https://github.com/acme/app/pull/7";

fn bash(command: &str, output: &str) -> Vec<(String, i64)> {
    candidates("Bash", &serde_json::json!({ "command": command }).to_string(), output)
}

fn seven() -> Vec<(String, i64)> {
    vec![("acme/app".to_owned(), 7)]
}

#[test]
fn a_command_that_names_gh_pr_create_gives_the_addresses_it_printed() {
    for command in ["gh pr create --fill", "out=$(gh pr create); echo \"$out\"", "git push && gh pr create | tail -1"] {
        assert_eq!(bash(command, &format!("Creating pull request\n\n{URL}\n")), seven(), "{command}");
    }
    assert_eq!(candidates("commandExecution", "/bin/zsh -lc \"gh pr create --fill\"", URL), seven());
    assert_eq!(candidates("commandExecution", r#"{"command":["bash","-lc","gh pr create --fill"]}"#, URL), seven());
    assert!(bash("gh pr view 7 --json url -q .url", URL).is_empty());
    assert!(candidates("Read", &serde_json::json!({ "command": "gh pr create" }).to_string(), URL).is_empty());
}

#[test]
fn only_a_whole_line_that_is_an_address_on_github_counts() {
    let not = [
        format!("see {URL}"),
        format!("    {URL}"),
        format!("{URL}/files"),
        format!("{URL}#issuecomment-1"),
        format!("{URL}?x=1"),
        "http://github.com/acme/app/pull/7".to_owned(),
        "https://github.com.evil.test/acme/app/pull/7".to_owned(),
        "https://user@github.com/acme/app/pull/7".to_owned(),
        "https://github.com/../app/pull/7".to_owned(),
        "https://github.com/acme/app/pull/07".to_owned(),
        "https://github.com/acme/app/pull/0".to_owned(),
        "https://github.com/acme/app/pull/+7".to_owned(),
        "https://github.com/acme/app/pull/99999999999".to_owned(),
        format!("https://github.com/{}/app/pull/7", "a".repeat(40)),
    ];
    for output in not {
        assert!(bash("gh pr create", &output).is_empty(), "{output}");
    }
}

#[test]
fn what_is_read_and_what_is_asked_about_are_bounded() {
    let long = format!("gh pr create {}", "x".repeat(INPUT_BYTES));
    assert!(bash(&long, URL).is_empty());
    let early = format!("{URL}\n{}", "x\n".repeat(OUTPUT_BYTES));
    assert!(bash("gh pr create", &early).is_empty());
    let late = format!("{}{URL}\n", "x\n".repeat(OUTPUT_BYTES));
    assert_eq!(bash("gh pr create", &late), seven());
    let many: String = (1..=9).chain([9]).map(|number| format!("https://github.com/acme/app/pull/{number}\n")).collect();
    let asked: Vec<i64> = bash("gh pr create", &many).into_iter().map(|(_, number)| number).collect();
    assert_eq!(asked, [6, 7, 8, 9], "the last, each once");
}
