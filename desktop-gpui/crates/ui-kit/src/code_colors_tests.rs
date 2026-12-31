use std::process::Command;

use gpui::{div, prelude::*, Context, Hsla, TestAppContext, Window};
use gpui_component::highlighter::LanguageRegistry;
use gpui_component::text::TextView;
use gpui_component::ThemeMode;

use super::*;
use crate::px;

/// Set for the child process of the drawing test.
const CHILD: &str = "FUGUE_TEST_DRAW";

fn styles_of(grammar: &str, code: &str) -> Highlights {
    PAINTER.with(|painter| painter.borrow_mut().parse_budget = None);
    colours(grammar, code, &HighlightTheme::default_dark())
}

/// True if some run has a colour: a grammar that is missing, or a query that captures nothing, gives one plain run.
fn coloured(grammar: &str, code: &str) -> bool {
    styles_of(grammar, code).iter().any(|(_, style)| style.color.is_some())
}

/// The colour of the first byte of `token` in `code`.
fn colour_of(grammar: &str, code: &str, token: &str) -> Option<Hsla> {
    let at = code.find(token).unwrap_or(code.len());
    styles_of(grammar, code).iter().find(|(range, _)| range.contains(&at)).and_then(|(_, style)| style.color)
}

#[test]
fn every_grammar_colours_its_own_code() {
    register_grammars();
    let samples = [
        ("bash", "echo \"a\" # b"),
        ("css", "a { color: \"b\"; } /* c */"),
        ("go", "var a = \"b\" // c"),
        ("html", "<a href=\"b\">c</a>"),
        ("java", "class A { String b = \"c\"; }"),
        ("javascript", "const a = <b c=\"d\"/>;"),
        ("json", "{\"a\": 1}"),
        ("lua", "local a = \"b\" -- c"),
        ("markdown", "- a `b` [c](d)"),
        ("python", "a = \"b\"  # c"),
        ("rust", "let a = \"b\"; // c"),
        ("sql", "SELECT a FROM b WHERE c = 'd';"),
        ("toml", "a = \"b\" # c"),
        ("tsx", "const a: string = <b/>;"),
        ("typescript", "const a: string = \"b\";"),
        ("yaml", "a: \"b\" # c"),
    ];
    for (grammar, code) in samples {
        assert!(coloured(grammar, code), "{grammar}");
    }
}

/// A number, a string, a keyword and a comment each get the colour the others of their kind have.
#[test]
fn numbers_strings_keywords_and_comments_are_told_apart() {
    register_grammars();
    let rust = "let a = 42; let b = \"s\"; // c";
    let [keyword, number, string, comment] = ["let", "42", "\"s", "// c"].map(|token| colour_of("rust", rust, token));
    assert!(number.is_some() && number != string && keyword.is_some() && comment.is_some());
    let sql = "SELECT CASE WHEN a = 42 THEN 'x' ELSE 1.5 END FROM t; -- c";
    for token in ["SELECT", "CASE", "WHEN", "THEN", "ELSE", "END"] {
        assert_eq!(colour_of("sql", sql, token), keyword, "{token}");
    }
    let cases = [
        ("sql", sql, "42", number),
        ("sql", sql, "1.5", number),
        ("sql", sql, "'x'", string),
        ("sql", sql, "-- c", comment),
        ("java", "class A { int b = 42; String s = \"s\"; } // c", "42", number),
        ("java", "class A { int b = 42; String s = \"s\"; } // c", "\"s", string),
        ("lua", "local a = 42 -- c\nlocal b = \"s\"", "42", number),
        ("lua", "local a = 42 -- c\nlocal b = \"s\"", "\"s", string),
        ("toml", "a = 42 # c\nb = \"s\"", "42", number),
        ("toml", "a = 42 # c\nb = \"s\"", "\"s", string),
        ("css", "a { margin: 42px; content: \"s\"; } /* c */", "42", number),
        ("css", "a { margin: 42px; content: \"s\"; } /* c */", "\"s", string),
        ("yaml", "a: 42 # c\nb: \"s\"", "42", number),
        ("yaml", "a: 42 # c\nb: \"s\"", "\"s", string),
    ];
    for (grammar, code, token, expected) in cases {
        assert_eq!(colour_of(grammar, code, token), expected, "{grammar} {token}");
    }
    let java = "class A { void f() { int b = MAX_VALUE + other; } }";
    assert_ne!(colour_of("java", java, "MAX_VALUE"), colour_of("java", java, "other"));
}

#[test]
fn a_small_rust_text_colours_the_calls_inside_its_macros() {
    register_grammars();
    let call = colour_of("rust", "fn f() { a.len(); }", "len");
    let small = "fn f() { println!(\"{}\", a.len()); }";
    let large = format!("{small}\n{}", "// a\n".repeat(2000));
    assert!(call.is_some());
    assert_eq!(colour_of("rust", small, "len"), call);
    assert_ne!(colour_of("rust", &large, "len"), call);
}

/// The Kit colours what a grammar hands on with no look at its shape, so only Markdown's inline text and the macros of a
/// small Rust text are handed on.
#[test]
fn no_grammar_hands_a_fence_or_a_script_to_another() {
    register_grammars();
    let registry = LanguageRegistry::singleton();
    for name in ["html", "javascript", "rust", "tsx", "typescript"] {
        assert!(registry.language(name).is_some_and(|config| config.injections.is_empty()), "{name}");
    }
    let fence = "```rust\nlet a = 1;\n```\n";
    assert_eq!(colour_of("markdown", fence, "let"), colour_of("markdown", fence, "a ="));
    assert!(coloured("markdown", "a **b** `c` [d](e)"));
}

/// A parser is used again for the next block: what it held before must not show in the colours.
#[test]
fn a_used_parser_colours_as_a_new_one_does() {
    let (first, next) = ("/* a comment left open", "fn a() {\n    let b = \"c\"; // d\n}\n");
    let theme = HighlightTheme::default_dark();
    let mut fresh = Painter::default();
    let expected = fresh.parse("rust", next, &theme).0;
    assert!(expected.iter().flatten().any(|(_, style)| style.color.is_some()));
    let mut used = Painter::default();
    used.parse("rust", first, &theme);
    assert_eq!(used.parse("rust", next, &theme).0, expected);
}

#[test]
fn a_block_that_grows_is_coloured_as_a_whole_one_and_past_the_bound_keeps_its_colours() {
    let theme = HighlightTheme::default_dark();
    let code = "let a = \"b\"; // c\n".repeat(REPARSE_BYTES / 10);
    let mut painter = Painter::default();
    let small = painter.paint("rust", &code[..100], &theme);
    assert_eq!(painter.paint("rust", &code[..200], &theme), Painter::default().paint("rust", &code[..200], &theme));
    assert!(small.iter().any(|(_, style)| style.color.is_some()) && painter.seen.len() == 1);
    let near = painter.paint("rust", &code[..REPARSE_BYTES], &theme);
    assert_eq!(painter.paint("rust", &code[..REPARSE_BYTES + 500], &theme), near);
    assert!(!near.is_empty());
}

/// A long block that only happens to start as a short one did is not that block grown.
#[test]
fn a_block_far_longer_than_a_remembered_one_is_parsed_whole() {
    let theme = HighlightTheme::default_dark();
    let line = "use std::collections::HashMap;\n";
    let file = format!("{line}{}", "let a = \"b\"; // c\n".repeat(REPARSE_BYTES / 10));
    let mut painter = Painter::default();
    painter.paint("rust", line, &theme);
    assert_eq!(painter.paint("rust", &file, &theme), Painter::default().paint("rust", &file, &theme));
}

#[test]
fn a_draw_that_has_had_its_share_leaves_further_blocks_plain() {
    let theme = HighlightTheme::default_dark();
    let large = "let a = \"b\"; // c\n".repeat(SMALL_BYTES / 10);
    let mut painter = Painter { spent: DRAW_BUDGET * 3 / 2, ..Painter::default() };
    assert!(painter.paint("rust", &large, &theme).is_empty());
    assert!(!painter.paint("rust", "let a = 1;", &theme).is_empty());
    painter.spent = DRAW_BUDGET * 3;
    assert!(painter.paint("rust", "let b = 2;", &theme).is_empty());
    // The next draw colours them: none was remembered as given up.
    painter.spent = Duration::ZERO;
    assert!(!painter.paint("rust", &large, &theme).is_empty());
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

/// Texts that stop the process inside tree-sitter-bash 0.23.3 and tree-sitter-yaml 0.7.2. The releases in the client
/// read them to the end: with an older one this test binary dies here.
#[test]
fn the_grammars_survive_texts_that_stopped_older_releases() {
    register_grammars();
    let deep: String = (0..700).map(|n| format!("{}k:\n", " ".repeat(n))).collect();
    let texts = [
        ("bash", "cat <<E $(\n".repeat(200)),
        ("bash", (0..200).map(|n| format!("cat <<E{n} $(\n")).collect()),
        ("yaml", "- ".repeat(1000)),
        ("yaml", deep),
    ];
    for (grammar, text) in texts {
        let mut parser = SyntaxHighlighter::new(grammar);
        parser.update(None, &Rope::from_str(&text), None);
        assert!(parser.tree().is_some(), "{grammar}");
    }
}

struct Shown(String);

impl Render for Shown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The text colour of the theme, as the window's root sets it: under another one the view takes the surface
        // for an inverted one and highlights nothing.
        let text = cx.theme().foreground;
        div().w(px(600.0)).h(px(600.0)).text_color(text).child(TextView::markdown("block", self.0.clone()))
    }
}

/// The highlighter here is in the place of the Kit's in both themes, and a draw ends its budget. It runs alone, in the
/// child process of the test below: no other test has registered the grammars for it.
#[gpui::test]
#[ignore = "the child process of the test below"]
fn draw_in_child(cx: &mut TestAppContext) {
    if std::env::var(CHILD).is_err() {
        return;
    }
    cx.update(gpui_component::init);
    PAINTER.with(|painter| painter.borrow_mut().parse_budget = None);
    for (round, mode) in [ThemeMode::Dark, ThemeMode::Light].into_iter().enumerate() {
        cx.update(|cx| crate::theme::apply(mode, cx));
        PAINTER.with(|painter| painter.borrow_mut().spent = DRAW_BUDGET);
        let (_, cx) = cx.add_window_view(|_, _| Shown(format!("```shell\necho {round}\n```\n")));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        PAINTER.with(|painter| {
            let painter = painter.borrow();
            let coloured = |seen: &Seen| seen.styles.iter().flatten().any(|(_, style)| style.color.is_some());
            assert!(painter.seen.iter().any(|seen| seen.grammar == "bash" && coloured(seen)), "{round}");
            assert_eq!(painter.spent, Duration::ZERO);
        });
    }
}

#[test]
fn a_drawn_block_is_coloured_here_with_the_grammars_registered_by_the_theme() {
    let Ok(this) = std::env::current_exe() else { panic!("no test binary") };
    let child = Command::new(this).args(["--exact", "code_colors::tests::draw_in_child", "--ignored"]).env(CHILD, "1").output();
    let Ok(child) = child else { panic!("the child did not start") };
    assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stderr));
    assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
}

/// `a<a,` takes the TypeScript grammar memory with the square of its length, on the UI thread here.
#[test]
fn a_typescript_block_is_parsed_only_while_it_is_small() {
    let code = "const a: number = 1;\n".repeat(1000);
    for grammar in ["typescript", "tsx"] {
        assert!(coloured(grammar, &code[..8 * 1024]), "{grammar}");
        assert!(!coloured(grammar, &code[..8 * 1024 + 1]), "{grammar}");
    }
    assert!(coloured("javascript", &code));
}

#[test]
fn an_html_block_colours_its_style_and_script() {
    let code = "<style>a { margin: 4px }</style>\n<script>const n = 1;</script>\n";
    assert!(colour_of("html", code, "margin").is_some());
    assert!(colour_of("html", code, "const").is_some());
}

#[test]
fn an_xml_block_is_not_read_as_a_page() {
    register_grammars();
    let code = "<style name=\"A\">\n  <item name=\"c\">margin: 4px</item>\n</style>\n";
    assert_eq!(colour_of("xml", code, "margin"), None);
    assert!(colour_of("html", code, "margin").is_some());
    // The tags XML shares with HTML keep their colours.
    assert!(colour_of("xml", code, "style name").is_some());
}

#[test]
fn a_bare_block_is_coloured_as_what_it_plainly_is_and_the_apps_own_fence_is_not() {
    let theme = HighlightTheme::default_dark();
    let code = "cd /tmp/demo\nif true; then echo \"hi\"; fi --now";
    assert!(!super::block_colours(None, "git commit -m \"first\"", &theme).is_empty());
    assert!(super::block_colours(Some(crate::NO_GUESS.into()), code, &theme).is_empty());
    assert!(super::block_colours(None, "just some words", &theme).is_empty());
}

#[test]
fn a_guessed_xml_block_is_read_by_the_grammar_of_that_name() {
    let tag = crate::language_of(None, "<?xml version=\"1.0\"?>\n<a/>").unwrap_or_default();
    assert_eq!(crate::languages::grammar_of_tag(&tag), Some("xml"));
}

/// "Show full output" hands a card the whole of a text it has colours for the start of.
#[test]
fn a_card_is_parsed_whole_where_a_growing_block_keeps_its_old_colours() {
    let theme = HighlightTheme::default_dark();
    let short = "let a = 1;\n".repeat(REPARSE_BYTES / 10);
    let long = format!("{short}let b = 2;\n");
    let mut painter = Painter::default();
    painter.paint("rust", &short, &theme);
    let past = |styles: &Highlights| styles.iter().any(|(range, style)| range.start >= short.len() && style.color.is_some());
    assert!(!past(&painter.paint("rust", &long, &theme)));
    assert!(painter.card("rust", &long, &theme).is_some_and(|styles| past(&styles)));
}

#[test]
fn a_card_the_draw_had_no_time_for_is_coloured_at_a_later_one() {
    let theme = HighlightTheme::default_dark();
    let mut painter = Painter { spent: DRAW_BUDGET * 3, ..Painter::default() };
    assert_eq!(painter.card("rust", "let a = 1;", &theme), None);
    painter.spent = Duration::ZERO;
    assert!(painter.card("rust", "let a = 1;", &theme).is_some_and(|styles| !styles.is_empty()));
}

#[test]
fn a_card_that_is_never_parsed_in_time_is_tried_a_few_times_then_left_plain() {
    let theme = HighlightTheme::default_dark();
    let code = "let a = \"b\"; // c\n".repeat(4000);
    let mut painter = Painter { parse_budget: Some(Duration::ZERO), ..Painter::default() };
    let draw = |painter: &mut Painter| {
        painter.spent = Duration::ZERO;
        painter.card("rust", &code, &theme)
    };
    for _ in 1..CARD_PARSES {
        assert_eq!(draw(&mut painter), None);
    }
    assert_eq!(draw(&mut painter), Some(Vec::new()));
    // Nothing is parsed again, so nothing is spent.
    assert_eq!(draw(&mut painter), Some(Vec::new()));
    assert_eq!((painter.spent, painter.seen.len()), (Duration::ZERO, 1));
}

#[gpui::test]
fn a_caller_is_answered_as_a_card_and_told_when_there_was_no_time(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::theme::apply(ThemeMode::Dark, cx);
        let short = "let a = 1;\n".repeat(REPARSE_BYTES / 10);
        let long = format!("{short}let b = 2;\n");
        let theme = cx.theme().highlight_theme.clone();
        PAINTER.with(|painter| painter.borrow_mut().parse_budget = None);
        colours("rust", &short, &theme);
        PAINTER.with(|painter| painter.borrow_mut().spent = DRAW_BUDGET * 3);
        assert_eq!(crate::code_highlights("rust", &long, cx), None);
        PAINTER.with(|painter| painter.borrow_mut().spent = Duration::ZERO);
        let styles = crate::code_highlights("rust", &long, cx).unwrap_or_default();
        assert!(styles.iter().any(|(range, style)| range.start >= short.len() && style.color.is_some()));
    });
}

/// A card has the limits of a block: a long run is left out of the parse, and a TypeScript text past its own stays plain.
#[test]
fn a_card_has_the_limits_of_a_block_and_its_colours_keep_their_places() {
    PAINTER.with(|painter| painter.borrow_mut().parse_budget = None);
    let theme = HighlightTheme::default_dark();
    let large = "let a = 1;\n".repeat(1000);
    assert_eq!(card_colours("typescript", &large, &theme), Some(Vec::new()));
    let code = format!("let a = \"{}\"; // c\n", "A".repeat(20_000));
    let comment = code.find("//").unwrap_or_default();
    let styles = card_colours("rust", &code, &theme).unwrap_or_default();
    // Where the comment is in the whole text, not where it was in what was parsed.
    assert!(styles.iter().any(|(range, style)| range.start == comment && style.color.is_some()), "{styles:?}");
}
