//! Which calls created a pull request, and which only speak of one.

use super::*;

const URL: &str = "https://github.com/acme/app/pull/7";

fn bash(command: &str, output: &str) -> Vec<(String, i64)> {
    created("Bash", &serde_json::json!({ "command": command }).to_string(), output)
}

fn seven() -> Vec<(String, i64)> {
    vec![("acme/app".to_owned(), 7)]
}

#[test]
fn a_script_that_runs_gh_pr_create_owns_the_address_it_printed() {
    let heredoc = "git push -u origin x && gh pr create --title \"feat: a (b)\" --body \"$(cat <<'EOF'\nit's done) \"\nEOF\n)\"";
    let after = "cat > body.md <<'EOF'\nit's \"unbalanced (\nEOF\ngh pr create --body-file body.md";
    let commands = [
        "gh pr create --fill",
        "cd app && GH_PROMPT_DISABLED=1 gh pr create -t x -b y",
        "gh -R acme/app pr new --fill",
        "bash -lc 'gh pr create --fill'",
        "cd app && git push && gh pr create --body \"$(cat <<'EOF'\nbody\nEOF\n)\" 2>&1 | tail -1",
        "timeout 60 gh pr create --fill 2>&1",
        "git add . # don't\ngh pr create",
        heredoc,
        after,
    ];
    for command in commands {
        assert_eq!(bash(command, &format!("Creating pull request\n\n{URL}\n")), seven(), "{command}");
    }
    assert_eq!(created("commandExecution", "/bin/zsh -lc \"gh pr create --fill\"", URL), seven());
    assert_eq!(created("commandExecution", r#"{"command":["bash","-lc","gh pr create --fill"]}"#, URL), seven());
}

#[test]
fn a_request_that_is_only_spoken_of_viewed_or_merged_is_not_the_sessions() {
    let commands = [
        "gh pr view 7 --json url -q .url",
        "gh pr merge 7 --squash",
        "gh pr comment 7 -b 'gh pr create'",
        "echo \"gh pr create\"",
        "echo gh pr create",
        "grep -r 'gh pr create' .",
        "# gh pr create",
        "cat <<EOF\ngh pr create\nEOF",
        "gh pr create --help",
        "gh pr create --web",
        "git commit -m \"then run; gh pr create\"",
    ];
    for command in commands {
        assert_eq!(bash(command, URL), [], "{command}");
    }
    assert_eq!(created("Read", &serde_json::json!({ "command": "gh pr create" }).to_string(), URL), []);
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
        format!("a pull request for branch \"x\" already exists:\n{URL}"),
    ];
    for output in not {
        assert_eq!(bash("gh pr create", &output), [], "{output}");
    }
}

#[test]
fn more_addresses_than_creations_name_none_and_a_repeated_one_counts_once() {
    let two = format!("https://github.com/acme/app/pull/3\n{URL}\n");
    assert_eq!(bash("cat notes; gh pr create", &two), []);
    assert_eq!(bash("gh pr create && gh pr create --head y", &two).len(), 2);
    assert_eq!(bash("gh pr create", &format!("{URL}\n{URL}\n")), seven());
}

#[test]
fn what_is_read_is_bounded() {
    let long = format!("gh pr create {}", "x".repeat(INPUT_BYTES));
    assert_eq!(bash(&long, URL), []);
    let early = format!("{URL}\n{}", "x\n".repeat(OUTPUT_BYTES));
    assert_eq!(bash("gh pr create", &early), []);
    let late = format!("{}{URL}\n", "x\n".repeat(OUTPUT_BYTES));
    assert_eq!(bash("gh pr create", &late), seven());
    assert_eq!(read(&"$(".repeat(100_000), 0).creations, 0);
    assert_eq!(read("gh pr create", DEPTH + 1).creations, 0);
}

/// The create may have failed here, and the address be of a request that was only looked at.
#[test]
fn an_address_that_something_else_may_have_printed_is_not_linked() {
    let exists = format!("a pull request for branch \"x\" into branch \"main\" already exists:\n{URL}\n{URL}\n");
    let commands = [
        "gh pr create --fill || gh pr view --json url -q .url",
        "gh pr create --fill 2>/dev/null || gh pr view --json url -q .url",
        "gh pr create --fill | tail -3; cat CHANGELOG.md",
        "gh pr create --fill 2>&1 | tail -3\ncat CHANGELOG.md",
        "gh pr view --json url -q .url || gh pr create --fill",
        "gh pr create --fill; gh pr view --json url -q .url",
        "url=$(gh pr create) || url=$(gh pr view --json url -q .url); echo \"$url\"",
        "bash -lc 'gh pr create --fill || cat notes.md'",
        "(gh pr create)\ncat CHANGELOG.md",
        "gh pr view 7 --json url -q .url && gh pr create > /dev/null",
        "gh pr create >out.txt; true",
    ];
    for command in commands {
        assert_eq!(bash(command, URL), [], "{command}");
    }
    assert_eq!(bash("gh pr create --fill; gh pr view --json url -q .url", &exists), []);
    assert_eq!(bash("gh pr create --fill 2>&1", &exists), [], "named as there already, wherever else it stands");
}

#[test]
fn what_only_filters_or_cannot_print_an_address_does_not_hide_the_creation() {
    let commands = [
        "gh pr create --fill | tail -3",
        "gh pr create --fill 2>&1 | tail -n 3 | grep github",
        "gh pr create --fill 2>/dev/null; echo done",
        "gh pr create --fill || true",
        "set -e\ngit add -A\ngit commit -m x\ngit push\ngh pr create --fill",
        "gh pr create --fill &&\n  echo ok",
        "x=$((1<<4))\ngh pr create --body \"$((x))\"",
        "((x<<=2))\ngh pr create",
        "printf done && gh pr create",
        "gh pr create --body-file body.md && rm body.md",
        "export GH_PAGER=cat\nmkdir -p x && cd x && sleep 1 && test -f y && gh pr create",
        "gh pr view 7 >/dev/null 2>&1; gh pr create",
        "if [ -n \"$x\" ]; then gh pr create; fi",
    ];
    for command in commands {
        assert_eq!(bash(command, URL), seven(), "{command}");
    }
}

#[test]
fn quoting_and_arithmetic_are_not_read_as_commands_or_documents() {
    assert_eq!(bash("echo $'it\\'s; gh pr create'", URL), []);
    assert_eq!(bash("echo $((1<<4))\necho 'gh pr create'", URL), []);
    assert_eq!(bash("echo $((1<<4))\ngh pr create", URL), seven());
}

/// An `exit` before the creation can end the script well with only what was printed before it.
#[test]
fn a_script_that_may_end_well_before_it_creates_does_not_own_an_address_something_else_printed() {
    for command in [
        "gh pr view --json url -q .url 2>/dev/null && exit 0; gh pr create --fill",
        "if gh pr view --json url -q .url 2>/dev/null; then exit 0; fi\ngh pr create --fill",
    ] {
        assert!(bash(command, URL).is_empty(), "{command}");
    }
    assert_eq!(bash("cd x || exit 1; gh pr create --fill", URL), seven());
}

/// Whatever is not known to print no address may have printed the one there is.
#[test]
fn an_address_is_not_linked_beside_anything_that_is_not_understood() {
    let commands = [
        "out=$(gh pr create --fill) && gh pr view 7 --json url -q .url",
        "out=$(gh pr create --fill); echo \"$out\"",
        "sh -c 'gh pr create --fill' >/dev/null &&\ngh pr view 7 --json url -q .url",
        "gh pr create --fill ||\nprintf 'https://%s/acme/app/pull/7\n' github.com",
        "gh pr create --fill || echo -e https:\\\\x2f\\\\x2fgithub.com/acme/app/pull/7",
        "gh pr create --fill || echo $URL",
        "gh pr create --fill || $(cat next)",
        "gh pr create; cat notes.md",
        "gh pr create; curl -s example.test",
        "gh pr create; ./report.sh",
        "gh pr create; cat <<EOF\nhttps://github.com/acme/app/pull/7\nEOF",
        "gh pr create; echo x | cat notes.md",
        "gh pr create; tail -n 3 log",
        "gh pr create; git log -1 --format=%b",
        "gh pr create; cat notes.md >/dev/stderr",
        "gh pr create; exit 0",
        // The line with a space after it does not end the document, so the shell creates nothing.
        "cat > f <<'true'\ntext\ntrue \ngh pr create\ntrue",
        "cat <<'true'\nhttps://github.com/acme/app/pull/7\ntrue \ngh pr create\ntrue",
    ];
    for command in commands {
        assert_eq!(bash(command, URL), [], "{command}");
    }
}
