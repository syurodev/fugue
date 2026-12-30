use gpui::{div, prelude::*, Context, TestAppContext, Window};
use gpui_component::text::TextView;
use gpui_component::ThemeMode;

use super::*;
use crate::px;

fn coloured(grammar: &str, code: &str) -> bool {
    register_newer_grammars();
    PAINTER.with(|painter| painter.borrow_mut().parse_budget = None);
    !colours(grammar, code, &HighlightTheme::default_dark()).is_empty()
}

#[test]
fn every_grammar_colours_its_own_code() {
    let samples = [
        ("bash", "echo \"a\" # b"),
        ("css", "a { color: \"b\"; } /* c */"),
        ("go", "var a = \"b\" // c"),
        ("html", "<a href=\"b\">c</a>"),
        ("java", "class A { String b = \"c\"; }"),
        ("javascript", "const a = <b c=\"d\"/>;"),
        ("lua", "local a = \"b\" -- c"),
        ("markdown", "# a"),
        ("sql", "SELECT a FROM b WHERE c = 'd';"),
        ("toml", "a = \"b\" # c"),
        ("tsx", "const a: string = <b/>;"),
        ("yaml", "a: \"b\" # c"),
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
    register_newer_grammars();
    let deep: String = (0..700).map(|n| format!("{}k:\n", " ".repeat(n))).collect();
    let texts = [
        ("bash", "cat <<E $(\n".repeat(200)),
        ("bash", (0..200).map(|n| format!("cat <<E{n} $(\n")).collect()),
        ("yaml", "- ".repeat(1000)),
        ("yaml", deep),
    ];
    for (grammar, text) in texts {
        SyntaxHighlighter::new(grammar).update(None, &Rope::from_str(&text), None);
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

/// The highlighter here is in the place of the Kit's in both themes, and a draw ends its budget.
#[gpui::test]
fn a_drawn_block_is_coloured_here(cx: &mut TestAppContext) {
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
            assert!(painter.seen.iter().any(|seen| seen.grammar == "bash" && seen.styles.is_some()), "{round}");
            assert_eq!(painter.spent, Duration::ZERO);
        });
    }
}
