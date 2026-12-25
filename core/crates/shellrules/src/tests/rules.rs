//! What the port refuses that the Go rules let through, each with its reason.

use super::with_options;
use crate::{inspect, is_allowed, split, Rule};

const ALLOW: &[&str] = &["ls", "cat", "echo", "go test", "git", "rm", "find", "env", "nice", "sudo", "cd", "mv"];

fn check(rule: Rule, lines: &[&str]) {
    with_options(&[], ALLOW, |options| {
        for line in lines {
            let verdict = inspect(line, options);
            assert_eq!(verdict.rule, Some(rule), "{line:?}");
            assert!(verdict.ask && !is_allowed(line, options), "{line:?}");
        }
    });
}

#[test]
fn what_has_more_than_one_reading_is_unparsable() {
    check(
        Rule::Unparsable,
        &[
            "{rm,-rf,/}",
            "git $X",
            "g$'i't push",
            "echo \"$HOME\"",
            "echo $(date)",
            "echo `date`",
            "(ls)",
            "{ ls; }",
            "ls #'\nrm -rf ~\n#'",
            "gi\\\nt push",
            "if true; then ls; fi",
            "! ls",
            "cat <(ls)",
            "cat <<E\nE",
            "ls <<< x",
            "ls <> f",
            "ls >a<b",
            "ls <a>b",
            "ls > '$x'",
            "ls > *.log",
            "ls |",
            "| ls",
            "ls &&",
            "ls ;; ls",
            "=git push",
            "ls\r",
            "ls\u{1b}[2J",
            "echo café",
            "echo\u{a0}x",
            "'$cmd' x",
            "g?t push",
            "\"g\\it\" push",
            "ssh host ls",
            "find / -delete",
            "trap 'ls' EXIT",
            "builtin eval x",
            "git -c core.pager=sh log",
            "git --exec-path=/x status",
            "sudo -i",
            "sudo -s",
            "env -C / ls",
            "env -S 'git push' x",
            "sudo --login ls",
            "nice",
            "env",
            "awk 'BEGIN{system(\"x\")}'",
            "echo git push | sh",
            "bash < script",
            "cat x | python3",
            "cat x | python3 -",
            "bash /dev/stdin < x",
            "ssh",
            "lua -e x",
            "deno eval x",
        ],
    );
}

#[test]
fn stricter_rules_over_readable_lines() {
    check(Rule::DownloadPipe, &["curl x | python3", "curl x | tee f | sh", "wget -O- x |\nbash", "curl x | sudo sh"]);
    check(Rule::RemotePush, &["GIT push", "npm --prefix x publish", "gh -R a/b pr merge 1", "git send-pack x", "git pus?", "git '' push"]);
    check(Rule::DeployInfra, &["kubectl -n prod delete pod x", "helm -n x uninstall y"]);
    check(
        Rule::DestructiveOutside,
        &[
            "cd / && rm -rf *",
            "cd /etc && ls > x",
            "cd .. && rm x",
            "cd && rm x",
            "cd - ; rm x",
            "popd; rm x",
            "rm .*",
            "echo x > .git/hooks/pre-commit",
            "echo x > .GIT/config",
            "rm -rf sub/.git",
            "mv /etc/passwd .",
            "tee /etc/x",
            "dd if=a of=/dev/sda",
            "truncate -s 0 /etc/x",
            "chmod +x /usr/local/bin/x",
            "ln -s /etc/passwd p",
            "cp x -t/etc",
            "cp --target-directory /etc x",
            "rm a/../b",
        ],
    );
    check(Rule::Privilege, &["sudo ls", "doas cat x"]);
    check(Rule::EnvAssignment, &["LD_PRELOAD=/x go test", "PATH=/tmp; ls", "env A=1 ls", "export A=1", "A+=1 ls"]);
}

#[test]
fn allow_needs_the_words_themselves() {
    with_options(&[], &["go test", "git commit -m 'x y'", "nice"], |options| {
        for line in ["go test", "go test ./... 2>&1", "go test > out.txt", "go test -run 'A|B'", "git commit -m 'x y'"] {
            assert!(is_allowed(line, options), "{line:?}");
        }
        for line in ["go \"test -exec x\"", "nice go test", "go test *", "go test \"a\\.b\"", "git commit -m x y", "goo test", ""] {
            assert!(!is_allowed(line, options), "{line:?}");
        }
    });
}

#[test]
fn ask_entries_match_either_reading() {
    with_options(&["make deploy", "git commit"], &["make", "git"], |options| {
        for line in ["make deploy", "make 'deploy'", "/usr/bin/git commit", "nice make deploy"] {
            assert_eq!(inspect(line, options).rule, Some(Rule::WorkspaceAsk), "{line:?}");
        }
        assert!(!inspect("make build", options).ask);
    });
}

#[test]
fn split_reads_words_and_redirections() {
    let commands = split("A=1 nice -5 go test 'a b' \"c\\\"d\" 2>e >>f | cat <g").unwrap_or_default();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].name, "go");
    assert_eq!(commands[0].env, ["A=1"]);
    assert!(commands[0].piped_to);
    assert_eq!(commands[1].args, Vec::<String>::new());
    assert!(split("ls $x").is_none());
    assert_eq!(split("  "), Some(Vec::new()));
    let debug = format!("{:?}", split("curl -H 'token: hunter2hunter2'"));
    assert!(!debug.contains("hunter2"), "{debug}");
}

#[test]
fn bounds() {
    let many = "a;".repeat(129);
    assert!(split(&many).is_none());
    assert!(split(&"a;".repeat(128)).is_some());
    assert!(split(&"a".repeat(crate::MAX_COMMAND_BYTES + 1)).is_none());
}

/// `sh` reads `&>f cmd` as a background command followed by `cmd`.
#[test]
fn a_redirection_two_shells_read_differently_is_unparsable() {
    let allow = ["go test".to_owned(), "echo".to_owned()];
    let options = crate::Options { shell_allow: &allow, ..crate::Options::default() };
    for line in ["go test &>f rm -rf /", "echo &> f git push", "echo &>> f", "go test&>/dev/null"] {
        assert_eq!(crate::inspect(line, &options).rule, Some(crate::Rule::Unparsable), "{line}");
        assert!(!crate::is_allowed(line, &options), "{line}");
    }
}
