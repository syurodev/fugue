use std::process::Command;

use super::*;

/// Set for the child process of the crash test: which of `CRASHES` it hands to the grammar.
const CHILD: &str = "FUGUE_TEST_CRASH_TEXT";

/// Shell texts that stop the process inside tree-sitter-bash.
fn crashes() -> [String; 2] {
    ["cat <<E $(\n".repeat(200), (0..200).map(|n| format!("cat <<E{n} $(\n")).collect()]
}

fn coloured(grammar: &str, code: &str) -> bool {
    !colours(grammar, code, &HighlightTheme::default_dark()).is_empty()
}

#[test]
fn every_grammar_colours_its_own_code() {
    let samples = [
        ("bash", "echo \"a\" # b"),
        ("go", "var a = \"b\" // c"),
        ("json", "{\"a\": 1}"),
        ("python", "a = \"b\"  # c"),
        ("rust", "let a = \"b\"; // c"),
        ("typescript", "const a: string = \"b\";"),
    ];
    for (grammar, code) in samples {
        assert!(coloured(grammar, code), "{grammar}");
    }
}

/// A parser is used again for the next block: what it held before must not show in the colours.
#[test]
fn a_used_parser_colours_as_a_new_one_does() {
    let (first, next) = ("/* a comment left open", "fn a() {\n    let b = \"c\"; // d\n}\n");
    let theme = HighlightTheme::default_dark();
    let mut fresh = Painter::default();
    let expected = fresh.parse("rust", next, &theme);
    let mut used = Painter::default();
    used.parse("rust", first, &theme);
    assert_eq!(used.parse("rust", next, &theme), expected);
}

#[test]
fn a_block_that_grows_is_coloured_as_a_whole_one_and_past_the_bound_keeps_its_colours() {
    let theme = HighlightTheme::default_dark();
    let code = "let a = \"b\"; // c\n".repeat(REPARSE_BYTES / 10);
    let mut painter = Painter::default();
    let small = painter.paint("rust", &code[..100], &theme);
    assert_eq!(painter.paint("rust", &code[..200], &theme), Painter::default().paint("rust", &code[..200], &theme));
    assert!(!small.is_empty() && painter.seen.len() == 1);
    let near = painter.paint("rust", &code[..REPARSE_BYTES], &theme);
    assert_eq!(painter.paint("rust", &code[..REPARSE_BYTES + 500], &theme), near);
    assert!(!near.is_empty());
}

#[test]
fn a_block_that_was_given_up_stays_plain_as_it_grows() {
    let theme = HighlightTheme::default_dark();
    let mut painter = Painter::default();
    let wide = "(".repeat(MAX_CHILDREN + 1);
    assert!(painter.paint("python", &wide, &theme).is_empty());
    let closed = format!("{wide}{}\na = 1\n", ")".repeat(MAX_CHILDREN + 1));
    assert!(painter.paint("python", &closed, &theme).is_empty());
}

#[test]
fn a_tree_too_wide_or_too_deep_stays_plain() {
    assert!(!coloured("python", &"(".repeat(MAX_CHILDREN + 1)));
    assert!(!coloured("python", &"a.".repeat(MAX_DEPTH as usize * 2)));
    assert!(coloured("python", &"a = 1\n".repeat(1000)));
}

#[test]
#[ignore = "the child process of the test below: it is meant to die"]
fn crash_in_child() {
    let Some(which) = std::env::var(CHILD).ok().and_then(|which| which.parse::<usize>().ok()) else { return };
    let text = &crashes()[which];
    SyntaxHighlighter::new("bash").update(None, &Rope::from_str(text), None);
}

/// Each text stops a process that hands it to the grammar, and none reaches the grammar here.
#[test]
fn a_text_that_crashes_the_grammar_stays_plain() {
    let Ok(this) = std::env::current_exe() else { panic!("no test binary") };
    for (which, text) in crashes().iter().enumerate() {
        let child =
            Command::new(&this).args(["--exact", "code_colors::tests::crash_in_child", "--ignored"]).env(CHILD, which.to_string()).output();
        let Ok(child) = child else { panic!("the child did not start") };
        assert!(!child.status.success(), "text {which} did not crash the grammar");
        assert!(!coloured("bash", text));
    }
}
