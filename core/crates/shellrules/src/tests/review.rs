//! Command lines that a review found could run without asking.

use super::{with_options, ROOT};
use crate::{inspect, is_allowed, Rule};

pub(super) const ALLOW: &[&str] = &[
    "ls",
    "cat",
    "echo",
    "go",
    "git",
    "rm",
    "env",
    "sudo",
    "cd",
    "chdir",
    "time",
    "timeout",
    "nice",
    "nohup",
    "cp",
    "mv",
    "ln",
    "install",
    "bash",
    "sh",
    "python3",
    "node",
    "perl",
    "ruby",
    "fish",
    "tclsh",
    "rbash",
    "mksh",
    "zsh",
    "rzsh",
    "static-sh",
    "sed",
    "gsed",
    "awk",
    "gawk",
    "php",
    "npm",
    "pnpm",
    "yarn",
    "docker",
    "podman",
    "chgrp",
    "hash",
    "read",
    "getopts",
    "printf",
    "find",
];

/// Each line asks under `rule` and is not allowed, although every program is on the allow list.
pub(super) fn asks(rule: Rule, lines: &[&str]) {
    with_options(&[], ALLOW, |options| {
        for line in lines {
            let verdict = inspect(line, options);
            assert_eq!(verdict.rule, Some(rule), "{line:?}");
            assert!(verdict.ask && !is_allowed(line, options), "{line:?}");
        }
    });
}

pub(super) fn unparsable(lines: &[&str]) {
    asks(Rule::Unparsable, lines);
}

/// The lines stay quiet: the stricter reading did not take them.
pub(super) fn quiet(lines: &[&str]) {
    with_options(&[], ALLOW, |options| {
        for line in lines {
            let verdict = inspect(line, options);
            assert!(!verdict.ask, "{line:?} {:?}", verdict.rule);
        }
    });
}

#[test]
fn a_descriptor_is_one_digit() {
    unparsable(&["timeout 10>f rm -rf /", "timeout 10<f rm -rf /", "echo 10>&1", "nice -- -x", "env -- -rf", "nohup -- -x"]);
    quiet(&["ls 2>/dev/null", "ls 2>&1", "echo '10'>f"]);
}

#[test]
fn env_takes_any_name_before_the_equals_sign() {
    asks(
        Rule::DestructiveOutside,
        &["env a.b=1 rm -rf /", "env 1=1 rm -rf /", "env -- A=1 rm -rf /", "env -i -- a-b=1 rm -rf /", "sudo a.b=1 rm -rf /"],
    );
    asks(Rule::EnvAssignment, &["env a.b=1 ls", "env 1=1 ls", "env -- A=1 ls"]);
}

#[test]
fn time_writes_no_file() {
    unparsable(&["time -o f ls", "time -of ls", "time -f x ls", "time --output=f ls", "time --output f ls", "time --format=x ls"]);
    quiet(&["time -p ls"]);
}

#[test]
fn every_spelling_of_a_target_directory_counts() {
    asks(
        Rule::DestructiveOutside,
        &[
            "cp -t /etc a",
            "cp -at /etc a",
            "cp -t/etc a",
            "cp --t=/etc a",
            "cp --target /etc a",
            "mv --targ=/etc a",
            "install -Dt /etc a",
            "install --target-dir=/etc a",
            "install -vt .git/hooks a",
            "ln -st /etc a",
            "ln --target-directory /etc a",
        ],
    );
    quiet(&["cp -t sub a", "ln -s a b", "install -m 644 a b"]);
}

#[test]
fn a_piped_shell_is_seen_behind_option_values() {
    unparsable(&[
        "cat x | bash -o errexit",
        "cat x | bash +o errexit",
        "cat x | bash -O extglob",
        "cat x | bash +O extglob",
        "cat x | bash -xo errexit",
        "cat x | bash --rcfile f",
        "cat x | bash --init-file f",
        "cat x | bash +x",
        "cat x | bash -xs a",
        "cat x | python3 -W ignore",
        "cat x | python3 -X dev",
        "cat x | node -r ./a",
        "cat x | node --require ./a",
        "cat x | node --import ./a",
        "cat x | perl -I lib",
        "cat x | perl -M strict",
        "cat x | ruby -I lib -r set",
        "cat x | rbash",
        "cat x | rzsh",
        "cat x | static-sh",
        "cat x | mksh",
        "cat x | tclsh",
        "fish -C 'rm x'",
        "fish --command 'rm x'",
        "fish --init-command='rm x'",
        "fish --init-c 'rm x'",
    ]);
    quiet(&["cat x | bash run.sh", "cat x | python3 -Wignore run.py", "cat x | node -r ./a run.js"]);
}

#[test]
fn an_argument_after_a_duplication_is_not_lost() {
    unparsable(&["git >& -push", "git <& -push", "git >&  - push", "echo >!f", "echo >>!f", "echo >&!f", "echo >|!f", "echo >|&f"]);
    quiet(&["ls >&-", "ls 2>&1", "echo '!x' > f"]);
}

#[test]
fn a_change_into_git_metadata_is_leaving() {
    asks(
        Rule::DestructiveOutside,
        &["cd .git && echo x > hooks/pre-commit", "cd sub/.GIT/hooks && cp a pre-commit", "chdir /etc && rm x", "chdir .git && rm x"],
    );
    with_options(&[], ALLOW, |options| assert!(!inspect(&format!("chdir {ROOT}/a && rm x"), options).ask));
}

#[test]
fn programs_that_run_other_programs_are_unparsable() {
    let programs = [
        "taskset",
        "setarch",
        "prlimit",
        "linux32",
        "linux64",
        "setpriv",
        "choom",
        "runcon",
        "dbus-run-session",
        "ssh-agent",
        "sg",
        "unbuffer",
        "coreutils",
        "emulate",
    ];
    for program in programs {
        unparsable(&[&format!("{program} rm")]);
    }
}

#[test]
fn git_forms_that_run_or_configure_ask() {
    unparsable(&[
        "git submodule foreach 'rm x'",
        "git rebase -x 'rm x' main",
        "git rebase --exec='rm x' main",
        "git rebase -ix 'rm x'",
        "git bisect run ./t",
        "git filter-branch --tree-filter x",
        "git difftool -x cmd",
        "git difftool --extcmd=cmd",
        "git grep -O less x",
        "git grep --open-files-in-pager=less x",
        "git fetch --upload-pack=cmd o",
        "git ls-remote --upload-pack cmd o",
        "git archive --remote=o --exec=cmd HEAD",
        "git clone -u cmd url",
        "git clone -c core.sshCommand=x url",
        "git clone --config=core.fsmonitor=x url",
        "git clone --template=t url",
        "git config core.hooksPath h",
        "git config --global alias.x '!rm'",
        "git config set core.pager less",
        "git config --unset core.pager",
        "git config -e",
        "git -C d -c a.b=c status",
    ]);
    asks(Rule::RemotePush, &["git send-pack --mirror o"]);
    quiet(&[
        "git config user.name",
        "git config --get user.name",
        "git config --global --list",
        "git config get user.name",
        "git switch -c topic",
        "git grep -c x",
        "git log -c",
        "git commit -c HEAD",
        "git rebase main",
        "git submodule update",
        "git bisect start",
    ]);
}

#[test]
fn go_options_naming_a_program_ask() {
    unparsable(&["go test -exec /tmp/x ./...", "go test --exec=x", "go build -toolexec x", "go vet -vettool=x", "go build --toolexec=x"]);
    quiet(&["go test ./..."]);
}

#[test]
fn sed_and_php_that_run_or_write_ask() {
    unparsable(&[
        "sed e f",
        "sed 1e f",
        "sed 's/a/b/e' f",
        "sed 's/a/b/w out' f",
        "sed 's|a|b|gw out' f",
        "sed 'w out' f",
        "sed -n '/x/W out' f",
        "sed '$!{e id' f",
        "sed -e p -e 'e id' f",
        "sed -ne 'e id' f",
        "sed --expression='e id' f",
        "sed --expr 'w x' f",
        "sed f -e 'e id'",
        "sed 'b x e id' f",
        "sed -f script f",
        "gsed 'e id' f",
        "sed \\ f",
        "sed *.x f",
        "php -B 'x();'",
        "php -R 'x();'",
        "php -E 'x();'",
    ]);
    quiet(&[
        "sed -n 1,5p f",
        "sed ':a;s/x/y/;t a' f",
        "sed 's/we/e/g' f",
        "sed -i.bak '/^w/d;s,e,w,2' f",
        "sed -e 'a\\' -e p f",
        "sed '/x/{p;q}' f",
        "sed 'y/abc/xyz/;$ a end' f",
    ]);
}

#[test]
fn publishing_under_any_spelling_asks() {
    asks(Rule::RemotePush, &["npm pu", "npm publ", "pnpm publi", "yarn pub", "docker build --push .", "podman build --push=true ."]);
}

#[test]
fn a_change_of_group_is_a_change_of_files() {
    asks(Rule::DestructiveOutside, &["chgrp g /etc/x", "chgrp -R g ..", "cd /etc && chgrp g x"]);
}

#[test]
fn builtins_that_set_variables_ask() {
    asks(Rule::EnvAssignment, &["hash -p /tmp/x git", "hash git", "read PATH", "getopts a PATH", "printf -v PATH x", "printf -vPATH x"]);
    quiet(&["hash -r", "printf '%s' -v"]);
}

#[test]
fn a_wrapper_takes_only_words_it_can_count() {
    unparsable(&["timeout * rm", "timeout [1] ls", "nice -n * ls", "env -u * ls", "env A=* ls", "timeout \"1\\0\" ls"]);
}

#[test]
fn awk_is_judged_by_its_program() {
    unparsable(&[
        "awk 'BEGIN{system(\"id\")}'",
        "awk '{print | \"sh\"}' f",
        "awk '{getline x}' f",
        "awk -f prog f",
        "awk -E prog",
        "gawk -i inplace 1 f",
        "gawk -l x 1",
        "gawk --load=x 1",
        "awk -e 'BEGIN{system(\"id\")}'",
        "gawk --source='BEGIN{system(1)}'",
        "awk -v f=system 'BEGIN{@f(1)}'",
        "awk *.awk f",
    ]);
    quiet(&["awk '$1 || $2' f", "awk '{print}' system.log", "awk -F '|' '{print $1}' f", "awk -v s='a|b' '{print s}' getline.txt"]);
}

#[test]
fn a_clobbering_redirection_takes_no_ampersand() {
    unparsable(&["ls >|& f", "ls >>|& f"]);
}
