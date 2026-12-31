use std::ops::Range;

use gpui::HighlightStyle;
use gpui_component::highlighter::HighlightTheme;

use super::*;
use crate::code_bounds::MAX_BYTES;
use crate::code_cut::{cut, Cut};
use crate::code_spans::Spans;
use crate::grammars::register_grammars;

/// Longer than any parse of these tests takes.
const AMPLE: Duration = Duration::from_secs(60);

/// Base64 as a font or an image is held, of about `length` bytes.
fn blob(length: usize) -> String {
    "d09GMgABAAAAA/IoABAAAAAC+Nw8AAPHC//AABAAAAAAAAAAAAAAAAAAAAAAAAAAAP0ZGVE0c=".repeat(length / 76 + 1)
}

/// A file as the app cuts it and the child reads it.
struct Done {
    cut: Cut<'static>,
    spans: Spans,
    folds: Vec<gpui_base::input::FoldRange>,
}

fn done(grammar: &str, text: &str, budget: Duration) -> Result<Done, Plain> {
    let cut = cut(text).into_owned();
    let parsed = parse(grammar, &cut.text, budget)?;
    Ok(Done { cut, spans: parsed.spans, folds: parsed.folds })
}

fn styles(done: &Done, range: Range<usize>) -> Vec<(Range<usize>, HighlightStyle)> {
    let part = done.cut.part(range.clone());
    done.cut.spread(done.spans.styles(part, &*HighlightTheme::default_dark()), range)
}

/// The colours of the last `length` bytes, counted from their own start.
fn end_of(grammar: &str, text: &str, length: usize) -> Vec<(Range<usize>, HighlightStyle)> {
    let Ok(done) = done(grammar, text, AMPLE) else { panic!("{grammar}: plain") };
    let from = text.len() - length;
    styles(&done, from..text.len()).into_iter().map(|(run, style)| (run.start - from..run.end - from, style)).collect()
}

fn coloured(runs: &[(Range<usize>, HighlightStyle)]) -> bool {
    runs.iter().any(|(_, style)| style.color.is_some())
}

/// Each place base64 is held in, and code after it: the code has the colours it has with a short blob in that place.
#[test]
fn code_after_a_cut_has_the_colours_it_has_without_one() {
    register_grammars();
    let cases = [
        ("css", "a { src: url(data:font/woff2;base64,", ") format(\"woff2\"); }\n", "b { color: red; margin: 4px } /* c */\n"),
        ("css", "a { src: url(\"data:font/woff2;base64,", "\"); }\n", "b { content: \"s\"; } /* c */\n"),
        ("html", "<p><img src=\"data:image/png;base64,", "\"></p>\n", "<a href=\"b\">c</a> <!-- d -->\n"),
        ("html", "<style>a { b: url(data:x;base64,", ") }</style>\n", "<p class=\"c\">d</p>\n"),
        ("json", "{\"data\": \"", "\",\n", "\"b\": [1, true, \"c\"]}\n"),
        ("javascript", "const font = \"", "\";\n", "const a = 1; // b\nfunction c(d) { return \"e\"; }\n"),
    ];
    for (grammar, head, tail, after) in cases {
        let text = format!("{head}{}{tail}{after}", blob(200_000));
        assert!(text.len() > MAX_BYTES);
        let short = format!("{head}{}{tail}{after}", blob(100));
        let runs = end_of(grammar, &text, after.len());
        assert!(coloured(&runs), "{grammar}");
        assert_eq!(runs, end_of(grammar, &short, after.len()), "{grammar}: {head}");
    }
}

/// A minified script has no long run to cut: it is parsed as it is, and what follows it keeps its colours.
#[test]
fn a_minified_script_is_parsed_whole() {
    register_grammars();
    let script = "var a=\"b//c\";function f(d){return d+1}/*e*/".repeat(3000);
    let after = "\nconst g = 2; // h\n";
    let text = format!("{script}{after}");
    let Ok(done) = done("javascript", &text, AMPLE) else { panic!("plain") };
    assert_eq!(done.cut.text.len(), text.len());
    assert_eq!(end_of("javascript", &text, after.len()), end_of("javascript", &format!("var a;{after}"), after.len()));
}

/// The page that had no colours (FUG-714): 256 KB, nearly all of it in a few lines of base64.
#[test]
fn a_page_that_is_mostly_base64_is_coloured() {
    register_grammars();
    let font = format!("@font-face {{ src: url(data:font/woff2;base64,{}) }}\n", blob(34_000));
    let text = format!("<html><head><style>\n{}</style></head>\n<body>\n{}</body></html>\n", font.repeat(7), "<p>t</p>\n".repeat(200));
    assert!(text.len() > 230_000);
    let Ok(done) = done("html", &text, AMPLE) else { panic!("plain") };
    assert!(done.cut.text.len() < 40_000, "{}", done.cut.text.len());
    assert!(coloured(&styles(&done, text.len() - 100..text.len())));
    assert!(!done.folds.is_empty());
}

fn plain(grammar: &str, text: &str, budget: Duration) -> Option<Plain> {
    done(grammar, text, budget).err()
}

#[test]
fn a_file_that_is_not_coloured_says_why() {
    register_grammars();
    let large = "let a = 1;\n".repeat(MAX_FILE_BYTES / 11 + 1);
    assert_eq!(plain("rust", &large, AMPLE), Some(Plain::TooLarge));
    // Between the block's limit and the file's: parsed here.
    assert_eq!(plain("rust", &large[..2 * MAX_BYTES], AMPLE), None);
    assert_eq!(plain("sql", &"$".repeat(200), AMPLE), Some(Plain::Dollars));
    let nested = format!("{}{}", "(".repeat(1000), ")".repeat(1000));
    assert_eq!(plain("python", &nested, AMPLE), Some(Plain::Shape));
    // Markdown is coloured by the Kit, which cannot be stopped: its width stays bounded.
    assert_eq!(plain("markdown", &"-\n".repeat(5000), AMPLE), Some(Plain::Shape));
    assert_eq!(plain("rust", &large[..4 * MAX_BYTES], Duration::ZERO), Some(Plain::TooSlow));
    // The parser of a text given up is not used again.
    assert_eq!(plain("rust", "let a = 1;\n", AMPLE), None);
}

/// A file of usual code at the limit has far more than 4096 parts in one node, and is coloured: its colouring is
/// bounded by time.
#[test]
fn a_wide_file_is_coloured() {
    register_grammars();
    let text = "let a = \"b\"; // c\n".repeat(5000);
    let Ok(done) = done("rust", &text, AMPLE) else { panic!("plain") };
    assert!(coloured(&styles(&done, text.len() - 18..text.len())));
}

/// The texts that stopped or held the app (FUG-705, #755), at the size a file may now have, on a stack as the child's:
/// a grammar that overflows it ends this test binary. What a text takes of time and memory is bounded by the process
/// around this (`fugue-native`, `colour`), and tested there.
#[test]
fn hostile_texts_at_the_files_limit_end_on_the_childs_stack() {
    let fill = |unit: &str| unit.repeat(MAX_FILE_BYTES / unit.len());
    let stairs = |line: &str| (0..700).map(|n| format!("{}{line}\n", " ".repeat(n))).collect::<String>();
    let heredocs: String = (0..MAX_FILE_BYTES / 20).map(|n| format!("cat <<E{n} $(\n")).collect();
    let cases = [
        ("bash", fill("cat <<E $(\n")),
        ("bash", heredocs),
        ("yaml", fill("- ")),
        ("yaml", stairs("k:")),
        ("python", stairs("if a:")),
        ("python", fill("(")),
        ("css", fill("a:\n ")),
        ("html", fill("cat <<E $(\n")),
        ("javascript", fill("[")),
        ("typescript", fill("a<")),
        ("json", fill("[")),
        ("html", fill("<a>")),
        ("rust", fill("{")),
        ("css", fill("a{")),
        ("lua", fill("[=[")),
        ("markdown", "> ".repeat(8000)),
    ];
    // Stopped where the child stops them: past that, its process is killed.
    let budget = Duration::from_millis(1800);
    for (grammar, text) in cases {
        let thread = std::thread::Builder::new().stack_size(64 * 1024 * 1024).spawn(move || done(grammar, &text, budget).map(drop));
        assert!(thread.is_ok_and(|thread| thread.join().is_ok()), "{grammar}");
    }
}

/// The Lua query is written for the last capture of a node: a constant is not left a plain name.
#[test]
fn a_lua_constant_has_the_colour_of_one() {
    register_grammars();
    let text = "local M = MAX\n";
    let Ok(done) = done("lua", text, AMPLE) else { panic!("plain") };
    let colour = |token: &str| {
        let at = text.find(token).unwrap_or(text.len());
        styles(&done, 0..text.len()).into_iter().find(|(part, _)| part.contains(&at)).and_then(|(_, style)| style.color)
    };
    assert!(colour("M =").is_some());
    assert_eq!(colour("M ="), colour("MAX"));
}

/// The page as the Code slot reads it: the parts have their colours, a long font inside `url(...)` cut or not.
#[test]
fn the_style_and_script_of_a_page_have_their_colours_past_a_long_font() {
    register_grammars();
    let tail = "b { margin: 4px }\n</style>\n<script>\nconst a = 1;\n</script>\n";
    let text = format!("<style>\na {{ src: url(data:font/woff2;base64,{}) }}\n{tail}", blob(200_000));
    let runs = end_of("html", &text, tail.len());
    for token in ["margin", "4px", "const", "1;"] {
        let Some(at) = tail.find(token) else { panic!("{token}") };
        assert!(runs.iter().any(|(part, style)| part.contains(&at) && style.color.is_some()), "{token}");
    }
}
