//! Command lines the second review found.

use super::review::{asks, quiet, unparsable};
use crate::Rule;

#[test]
fn a_delimiter_inside_a_bracket_does_not_end_the_expression() {
    unparsable(&[
        "sed 's/[/]/;/;e echo X;#/p' f",
        "sed 's/[[:alpha:]/]/;/;e id;#/' f",
        "sed '/[/]/e id' f",
        "sed 's/[/x/' f",
        "sed 's/a[\\]/b/' f",
        "sed 's/\\c[/x/' f",
    ]);
    quiet(&["sed 's/[^/]*$//' f", "sed 's/[]/]//g' f", "sed 's/[[:space:]/]*$//' f", "sed '/^[^#]/p' f", "sed 's/[\\/]//' f"]);
}

#[test]
fn a_comment_and_a_file_name_end_at_the_newline() {
    unparsable(&["sed '#c\\\ne id' f", "sed 'r x\\\ne id' f", "sed 'R x\\\ne id' f"]);
    quiet(&["sed 'a\\\ne is text' f", "sed '# c\np' f"]);
}

#[test]
fn a_line_length_and_an_empty_suffix_take_their_word() {
    unparsable(&["sed --line-length 5 'e id' f", "sed --l 5 'e id' f", "sed -i '' 'e id' f", "sed -I '' 'e id' f"]);
    quiet(&["sed --line-length=5 -n p f", "sed -i '' s/a/b/ f"]);
}

#[test]
fn an_in_place_edit_outside_the_roots_asks() {
    asks(
        Rule::DestructiveOutside,
        &[
            "sed -i s/a/b/ /etc/x",
            "sed -i.bak -e p ../x",
            "sed --in-place=.b s/a/b/ .git/config",
            "gsed -ni 1p ~/x",
            "sed -i '' s/a/b/ /etc/x",
            "cd /etc && sed -i s/a/b/ hosts",
        ],
    );
    quiet(&["sed -i s/a/b/ f", "sed -n p /etc/x", "sed -i s,/etc,x, f"]);
}

#[test]
fn awk_writing_far_away_asks() {
    unparsable(&[
        "awk '{print > \"/etc/x\"}' f",
        "awk '{print >> \"~/x\"}' f",
        "awk '{printf \"a\" > (\"../x\")}' f",
        "gawk -e *.awk f",
        "gawk --source *.awk f",
        "gawk --source=*.awk f",
        "gawk -e*.awk f",
    ]);
    quiet(&["awk '$1 > 0' f", "awk '{print > \"out\"}' f"]);
}

#[test]
fn git_config_reads_only_what_is_plainly_a_read() {
    unparsable(&[
        "git config --file get core.sshCommand value",
        "git config -f list core.sshCommand value",
        "git config --file --get core.sshCommand value",
        "git config -- core.sshCommand --get",
        "git config --get-regexp x --comment y",
        "git config --comment=--get core.x v",
        "git config --list --value=x",
        "git clone --u cmd url",
        "git ls-remote --up=cmd url",
    ]);
    quiet(&["git config --file f --get core.x", "git config get --file f core.x", "git config -z --list", "git pull -u"]);
}

#[test]
fn builtins_that_evaluate_a_subscript_ask() {
    unparsable(&["let 'q[$(id)]=1'", "let x=1", "test -v 'a[$(id)]'", "test -R 'a[$(id)]'", "unset 'a[$(id)]'", "wait -p 'a[$(id)]'"]);
    quiet(&["test -v x", "test 'a[0]' != x", "unset x"]);
}

#[test]
fn an_interpreter_that_prompts_reads_its_input() {
    unparsable(&[
        "cat x | python3 --check-hash-based-pycs always",
        "cat x | node -C dev",
        "cat x | node --title t",
        "cat x | ruby -E utf-8",
        "cat x | ruby -C dir",
        "cat x | python3 -m code",
        "cat x | python3 -mpdb s.py",
        "cat x | python3 -Im asyncio",
        "cat x | python3 -m IPython",
        "cat x | bpython",
        "cat x | ptpython",
        "cat x | python3 -i s.py",
        "cat x | python3 -bi s.py",
    ]);
    quiet(&["cat x | python3 -m json.tool", "cat x | python3 s.py", "cat x | node s.js"]);
}

#[test]
fn append_and_duplicate_are_refused_and_input_duplication_is_input() {
    unparsable(&["ls >>& f", "ls >>&2", "bash <&3", "sh 0<&3", "python3 <&3"]);
    quiet(&["ls 2>&1", "cat <&3"]);
}

#[test]
fn an_exporter_that_pushes_asks() {
    asks(
        Rule::RemotePush,
        &[
            "docker buildx build -o type=registry .",
            "docker buildx build --output type=image,push=true .",
            "docker buildx build -otype=registry .",
            "podman build --output=type=image,name=x,push=1 .",
            "docker buildx bake --set '*.output=type=registry'",
        ],
    );
    quiet(&["docker buildx build -o type=local,dest=out ."]);
}

#[test]
fn a_shortened_git_config_option_is_a_write() {
    unparsable(&[
        "git config --c -l core.pager cmd",
        "git config --co -l core.pager cmd",
        "git config set --v -l core.pager cmd",
        "git config --lis",
    ]);
    quiet(&["git config --name-only --list", "git config --file=f --get core.x", "git config --default=x core.x"]);
}

#[test]
fn a_word_two_seds_read_differently_after_a_bare_option_asks() {
    unparsable(&["sed -i p f", "sed -i 1 f", "sed -i .bak s/a/b/ f", "sed -I bak f", "sed -i", "sed -l p f", "sed -n -l x p f"]);
    quiet(&["sed -i '' p f", "sed -i -e p f", "sed -i /x/d f", "sed -i '$d' f", "sed -i s/a/b/ f", "sed -i 1d f", "sed -l 5 p f"]);
}

#[test]
fn awk_writing_to_a_sink_is_quiet() {
    quiet(&["awk '{print > \"/dev/null\"}' f", "awk '{print > \"/dev/stderr\"}' f", "awk '{print >> \"/dev/stdout\"}' f"]);
    unparsable(&["awk '{print > \"/dev/nullx\"}' f", "awk '{print > \"/dev/sda\"}' f"]);
}
