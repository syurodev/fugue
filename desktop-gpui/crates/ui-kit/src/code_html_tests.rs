use std::time::Duration;

use gpui::Hsla;

use super::*;
use crate::grammars::register_grammars;

/// Longer than any parse of these tests takes.
fn ample() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn page(text: &str) -> Tree {
    register_grammars();
    let mut parser = Parser::new();
    let html = LanguageRegistry::singleton().language("html").and_then(|html| html.language);
    assert!(html.is_some_and(|html| parser.set_language(&html).is_ok()));
    let Some(tree) = parser.parse(text, None) else { panic!("no tree") };
    tree
}

fn styles(text: &str, deadline: Instant) -> Option<Vec<(Range<usize>, HighlightStyle)>> {
    block_styles("html", &page(text), text, &HighlightTheme::default_dark(), 4096, deadline)
}

/// The colour of the first byte of `token`, which stands once in `text`.
fn colour_of(text: &str, token: &str) -> Option<Hsla> {
    let Some(at) = text.find(token) else { panic!("{token}") };
    let styles = styles(text, ample())?;
    styles.into_iter().find(|(part, _)| part.contains(&at)).and_then(|(_, style)| style.color)
}

fn of(grammar: &str) -> Vec<&'static str> {
    let tree = page(grammar);
    parts(&tree, grammar).into_iter().map(|part| part.grammar).collect()
}

#[test]
fn each_type_is_read_as_its_language_and_any_other_stays_plain() {
    for (tag, grammars) in [
        ("<style>", &["css"][..]),
        ("<style type=\"text/css\">", &["css"]),
        ("<style lang=scss>", &[]),
        ("<style type=\"text/less\">", &[]),
        ("<script>", &["javascript"]),
        ("<SCRIPT TYPE='Module'>", &["javascript"]),
        ("<script type=\"application/json\">", &["json"]),
        ("<script type=importmap>", &["json"]),
        ("<script lang=\"ts\">", &["typescript"]),
        ("<script setup lang=\"ts\">", &["typescript"]),
        ("<script type=\"application/ld+json\">", &["json"]),
        ("<script type=\"application/geo+json\">", &["json"]),
        ("<script type=speculationrules>", &["json"]),
        ("<script type=\"text/x-template\">", &[]),
        ("<script type=\"x-shader/x-fragment\">", &[]),
    ] {
        let element = if tag.to_ascii_lowercase().starts_with("<style") { "style" } else { "script" };
        assert_eq!(of(&format!("<div>{tag}a{{}}</{element}></div>")), grammars, "{tag}");
    }
}

#[test]
fn the_parts_of_a_page_are_coloured_and_its_tags_still_are() {
    let text = "<style>a { margin: 4px }</style>\n<script>const n = 1;</script>\n\
                <script type=\"application/json\">{\"k\": true}</script>\n\
                <script lang=\"ts\">interface Shape {}</script>\n<p class=\"c\">words</p>\n";
    for token in ["margin", "4px", "const", "1;", "true", "interface", "p class", "class=", "c\">"] {
        assert!(colour_of(text, token).is_some(), "{token}");
    }
    assert_eq!(colour_of(text, "words"), None);
    assert_ne!(colour_of(text, "const"), colour_of(text, "1;"));
}

/// Without an end tag an element has no part: the page is left to the Kit, which colours its tags.
#[test]
fn an_element_left_open_has_no_part() {
    for text in ["<style>a { margin: 4px }", "<script>const a = \"</scr", "<p></p><script>", "<style></style>", "<style>a { }</style"] {
        assert!(of(text).is_empty(), "{text}");
    }
    assert_eq!(of("<script>a()</script><style>b { }"), ["javascript"]);
}

#[test]
fn a_page_of_many_parts_reads_only_so_many() {
    let text = "<script>var a;</script>\n".repeat(MAX_PARTS + 20);
    assert_eq!(parts(&page(&text), &text).len(), MAX_PARTS);
}

#[test]
fn past_the_deadline_no_part_is_read() {
    let text = "<script>const n = 1;</script>";
    let tree = page(text);
    let found = parts(&tree, text);
    let Some(at) = text.find("const") else { panic!("no const") };
    for (deadline, colour) in [(Instant::now(), false), (ample(), true)] {
        let mut spans = Spans::default();
        colour_parts(&mut spans, &found, text, 4096, deadline);
        let styles = spans.styles(at..at + 5, &*HighlightTheme::default_dark());
        assert_eq!(styles[0].1.color.is_some(), colour);
    }
}

#[test]
fn a_part_of_a_shape_too_wide_stays_plain_and_the_next_is_read() {
    let wide = "a();".repeat(5000);
    let text = format!("<script>{wide}</script><style>b {{ margin: 0 }}</style>");
    assert_eq!(colour_of(&text, "<script>a"), colour_of(&text, "<style>"));
    assert_eq!(styles(&text, ample()).and_then(|all| all.into_iter().find(|(part, _)| part.contains(&8))?.1.color), None);
    assert!(colour_of(&text, "margin").is_some());
}

/// In a chat block the parts are parsed on the UI thread: all its TypeScript has the bound of one TypeScript block.
#[test]
fn the_typescript_of_a_page_has_the_bound_of_one_block() {
    let part = |first: &str| format!("<script lang=ts>{first}\n{}</script>\n", "a();\n".repeat(1_000));
    let text = format!("{}{}<script>const b = 1;</script>", part("interface Early {{}}"), part("interface Late {{}}"));
    assert!(colour_of(&text, "interface Early").is_some());
    assert_eq!(colour_of(&text, "interface Late"), colour_of(&text, "a();\n</script>\n<script>const"));
    assert!(colour_of(&text, "const b").is_some());
}

/// The answer of the child holds only so many names (`code_wire`).
#[test]
fn a_name_has_one_place_however_many_parts_have_it() {
    let text = "<script>const a = 1;</script>\n".repeat(MAX_PARTS);
    let mut spans = Spans::default();
    colour_parts(&mut spans, &parts(&page(&text), &text), &text, 4096, ample());
    let names = spans.parts().1;
    assert!(!names.is_empty() && names.iter().all(|name| names.iter().filter(|other| *other == name).count() == 1));
}

/// As SVG has it: the mark is not CSS, and reading around it gave wrong colours.
#[test]
fn a_part_held_in_a_cdata_mark_stays_plain() {
    assert!(of("<svg><style><![CDATA[ a { fill: red } ]]></style></svg>").is_empty());
    assert!(of("<script>\n  <![CDATA[ a() ]]>\n</script>").is_empty());
    // Written as a comment of the language, the mark is read with it.
    assert_eq!(of("<style>/*<![CDATA[*/ a {} /*]]>*/</style>"), ["css"]);
}

/// A file that says it is XML has no parts: a `<style>` there is a tag like any other.
#[test]
fn xml_is_not_read_as_a_page() {
    register_grammars();
    let code = "<style name=\"A\">margin: 4px</style>";
    let colour = |grammar: &str, token: &str| {
        let at = code.find(token).unwrap_or_default();
        let Ok(parsed) = crate::code_parse::parse(grammar, code, Duration::from_secs(60)) else { panic!("{grammar}: plain") };
        let styles = parsed.spans.styles(0..code.len(), &*HighlightTheme::default_dark());
        styles.into_iter().find(|(part, _)| part.contains(&at)).and_then(|(_, style)| style.color)
    };
    assert_eq!(colour("xml", "margin"), None);
    assert!(colour("html", "margin").is_some() && colour("xml", "style name").is_some());
    for (path, grammar) in [("res/values/styles.xml", "xml"), ("a.xsd", "xml"), ("icon.svg", "html"), ("a.xhtml", "html")] {
        assert_eq!(crate::grammar_of_file(path), Some(grammar), "{path}");
    }
    assert_eq!(crate::grammar_of_tag("xml"), Some("xml"));
}
