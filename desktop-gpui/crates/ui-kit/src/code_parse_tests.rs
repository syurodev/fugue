use gpui::prelude::*;
use gpui::{Empty, Entity, Render, TestAppContext, VisualTestContext};
use gpui_component::highlighter::HighlightTheme;

use super::*;
use crate::code_bounds::MAX_BYTES;
use crate::code_worker::{held, Job};
use crate::grammars::register_grammars;

/// Longer than any parse of these tests takes.
const AMPLE: Duration = Duration::from_secs(60);

/// Base64 as a font or an image is held, of about `length` bytes.
fn blob(length: usize) -> String {
    "d09GMgABAAAAA/IoABAAAAAC+Nw8AAPHC//AABAAAAAAAAAAAAAAAAAAAAAAAAAAAP0ZGVE0c=".repeat(length / 76 + 1)
}

fn styles(done: &Done, range: Range<usize>) -> Vec<(Range<usize>, HighlightStyle)> {
    let part = done.cut.part(range.clone());
    done.cut.spread(done.spans.styles(part, &*HighlightTheme::default_dark()), range)
}

/// The colours of the last `length` bytes, counted from their own start.
fn end_of(grammar: &str, text: &str, length: usize) -> Vec<(Range<usize>, HighlightStyle)> {
    let Ok(done) = parse(grammar, text, AMPLE) else { panic!("{grammar}: plain") };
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
    let Ok(done) = parse("javascript", &text, AMPLE) else { panic!("plain") };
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
    let Ok(done) = parse("html", &text, AMPLE) else { panic!("plain") };
    assert!(done.cut.text.len() < 40_000, "{}", done.cut.text.len());
    assert!(coloured(&styles(&done, text.len() - 100..text.len())));
    assert!(!done.folds.is_empty());
}

fn plain(grammar: &str, text: &str, budget: Duration) -> Option<Plain> {
    parse(grammar, text, budget).err()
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
}

/// A file of usual code at the limit has far more than 4096 parts in one node, and is coloured: its colouring is
/// bounded by time.
#[test]
fn a_wide_file_is_coloured() {
    register_grammars();
    let text = "let a = \"b\"; // c\n".repeat(5000);
    let Ok(done) = parse("rust", &text, AMPLE) else { panic!("plain") };
    assert!(coloured(&styles(&done, text.len() - 18..text.len())));
}

/// The texts that stopped or held the app (FUG-705, #755), at the size a file may now have. Each runs where a file is
/// parsed, on a worker's stack: a grammar that overflows it ends this test binary.
#[test]
fn hostile_texts_at_the_files_limit_end() {
    register_grammars();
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
    for (grammar, text) in cases {
        let (grammar, dropped) = (SharedString::from(grammar), Arc::new(AtomicBool::new(false)));
        let answered = read(grammar.clone(), text.into(), dropped);
        assert!(answered.try_recv().is_ok(), "{grammar}");
    }
}

struct Host;

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

struct Editing<'a> {
    state: Entity<EditorState>,
    colours: FileColours,
    cx: &'a mut VisualTestContext,
}

impl Editing<'_> {
    fn open(cx: &mut TestAppContext) -> Editing<'_> {
        cx.update(gpui_component::init);
        register_grammars();
        held::start();
        let (_, cx) = cx.add_window_view(|_, _| Host);
        let state = cx.update(|window, cx| cx.new(|cx| EditorState::new(window, cx)));
        let colours = FileColours { grammar: "rust".into(), why: Why::default(), held: Rc::default(), text: "".into(), waiting: None };
        Editing { state, colours, cx }
    }

    fn show(&mut self, text: &str) {
        let (state, colours) = (&self.state, &mut self.colours);
        self.cx.update(|window, cx| state.update(cx, |_, cx| colours.update(None, &Rope::from_str(text), true, window, cx)));
    }

    fn parse(&mut self, jobs: Vec<Job>) {
        for job in jobs {
            job();
        }
        // The UI thread looks for the answer on its own clock.
        self.cx.executor().advance_clock(LONGEST_WAIT);
        self.cx.run_until_parked();
    }

    fn runs(&self, length: usize) -> Vec<(Range<usize>, HighlightStyle)> {
        self.colours.styles(&(0..length), &*HighlightTheme::default_dark())
    }
}

#[gpui::test]
fn a_file_is_plain_until_its_parse_beside_the_ui_thread_is_done(cx: &mut TestAppContext) {
    let mut editing = Editing::open(cx);
    let text = "let a = \"b\";\n";
    editing.show(text);
    assert_eq!(editing.runs(text.len()), [(0..text.len(), HighlightStyle::default())]);
    // "Nothing" and not "not known", on which the editor would ask the language's own reader, on the UI thread.
    assert_eq!(editing.colours.syntax_contexts(&(0..text.len())), Some(Vec::new()));
    let jobs = held::take();
    assert_eq!(jobs.len(), 1);
    editing.parse(jobs);
    assert!(coloured(&editing.runs(text.len())));
    // The same text again, as a redraw hands it over, is not read again.
    editing.show(text);
    assert!(held::take().is_empty());
}

#[gpui::test]
fn a_newer_text_keeps_the_colours_above_the_change_and_drops_the_older_parse(cx: &mut TestAppContext) {
    let mut editing = Editing::open(cx);
    let first = "let a = 1;\nlet b = 2;\n";
    editing.show(first);
    editing.parse(held::take());
    let second = "let a = 1;\nfn c() {}\n";
    editing.show(second);
    // "let a = 1;\n" is the same in both.
    let runs = editing.runs(second.len());
    assert!(coloured(&runs) && runs.last().is_some_and(|(run, style)| run.start <= 11 && *style == HighlightStyle::default()));
    let older = held::take();
    let third = "// d\n";
    editing.show(third);
    let newer = held::take();
    editing.parse(older);
    assert_eq!(editing.runs(third.len()), [(0..third.len(), HighlightStyle::default())]);
    editing.parse(newer);
    assert!(coloured(&editing.runs(third.len())));
}

#[test]
fn a_parse_dropped_before_its_turn_is_not_done() {
    let dropped = Arc::new(AtomicBool::new(true));
    let answered = read("rust".into(), "let a;\n".into(), dropped);
    assert!(answered.try_recv().is_err());
}
