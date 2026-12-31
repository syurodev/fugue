use fugue_store::{DetailDiffLine as DiffLine, DiffHunk};

use super::*;

/// Marks every `x` of the code.
fn marks(code: &str) -> Spans {
    code.match_indices('x').map(|(at, _)| (at..at + 1, HighlightStyle::default())).collect()
}

fn ranges(spans: &Spans) -> Vec<Range<usize>> {
    spans.iter().map(|(range, _)| range.clone()).collect()
}

fn hunk(lines: &[(DiffLineKind, &str)]) -> DiffHunk {
    let lines = lines.iter().map(|(kind, text)| DiffLine { kind: *kind, text: (*text).into(), old_line: 1, new_line: 1 }).collect();
    DiffHunk { header: "@@".into(), old_start: 1, new_start: 1, lines }
}

fn file_of(path: &str, hunks: Vec<DiffHunk>) -> DiffFile {
    DiffFile { path: path.into(), old_path: String::new(), added: 0, removed: 0, hunks }
}

#[test]
fn each_side_of_a_hunk_is_parsed_apart_and_lines_get_their_own_colours_back() {
    let lines = [(DiffLineKind::Context, "a x"), (DiffLineKind::Del, "old x"), (DiffLineKind::Add, "x")];
    let mut asked = Vec::new();
    let spans = diff_spans(&[file_of("a.rs", vec![hunk(&lines)])], |grammar, code| {
        asked.push((grammar.to_owned(), code.to_owned()));
        marks(code)
    });
    assert_eq!(asked, [("rust".into(), "a x\nold x\n".into()), ("rust".into(), "a x\nx\n".into())]);
    let at: Vec<Vec<(usize, usize)>> = spans.iter().map(|line| ranges(line).iter().map(|r| (r.start, r.end)).collect()).collect();
    assert_eq!(at, [[(2, 3)], [(4, 5)], [(0, 1)]]);
}

#[test]
fn a_card_of_many_hunks_parses_no_more_than_its_share() {
    let hunks = (0..200).map(|_| hunk(&[(DiffLineKind::Del, "x"), (DiffLineKind::Add, "x")])).collect();
    let mut asked = 0;
    let spans = diff_spans(&[file_of("a.rs", hunks)], |_, code| {
        asked += 1;
        marks(code)
    });
    assert_eq!((asked, spans.len()), (MAX_SIDES, 400));
    assert!(spans.first().is_some_and(|line| !line.is_empty()) && spans.last().is_some_and(Vec::is_empty));
}

#[test]
fn a_file_no_grammar_knows_and_a_side_nothing_takes_from_are_not_parsed() {
    let mut asked = 0;
    let added = [(DiffLineKind::Add, "x")];
    diff_spans(&[file_of("notes.unknown", vec![hunk(&added)]), file_of("a.rs", vec![hunk(&added)])], |_, code| {
        asked += 1;
        marks(code)
    });
    assert_eq!(asked, 1);
}

#[test]
fn a_numbered_listing_is_parsed_without_its_numbers() {
    let text = "     1\tx a\n     2\u{2192}b x\nnote x";
    let mut asked = String::new();
    let spans = file_spans(text, |code| {
        asked = code.to_owned();
        marks(code)
    });
    assert_eq!(asked, "x a\nb x\n");
    assert_eq!(ranges(&spans).iter().map(|range| text.get(range.clone())).collect::<Vec<_>>(), [Some("x"), Some("x")]);
    let plain = file_spans("x = 1", marks);
    assert_eq!(plain.first().map(|(range, _)| (range.start, range.end)), Some((0, 1)));
}

#[test]
fn a_later_draw_of_the_same_card_parses_nothing() {
    let (theme, other) = (HighlightTheme::default_dark(), HighlightTheme::default_light());
    let (mut kept, mut made) = (Kept::default(), 0);
    let mut get = |kept: &mut Kept, stamp, theme: &Arc<HighlightTheme>| {
        kept.get(
            "a",
            stamp,
            theme,
            |_, _| Some(Spans::new()),
            |_| {
                made += 1;
                Vec::new()
            },
        );
        made
    };
    assert_eq!(get(&mut kept, 1, &theme), 1);
    assert_eq!(get(&mut kept, 1, &theme), 1);
    assert_eq!(get(&mut kept, 2, &theme), 2);
    assert_eq!(get(&mut kept, 2, &other), 3);
}

#[test]
fn a_piece_with_no_colours_yet_is_asked_again_and_the_others_are_kept() {
    let theme = HighlightTheme::default_dark();
    let mut kept = Kept::default();
    let mut asked = Vec::new();
    let mut draw = |kept: &mut Kept, ready: &str| {
        let paint = |_: &str, code: &str| {
            asked.push(code.to_owned());
            ready.contains(code).then(|| marks(code))
        };
        let spans = kept.get("a", 1, &theme, paint, |paint| vec![paint("rust", "x"), paint("rust", " x")]);
        (spans.iter().map(Vec::len).collect::<Vec<_>>(), std::mem::take(&mut asked))
    };
    assert_eq!(draw(&mut kept, "x"), (vec![1, 0], vec!["x".into(), " x".into()]));
    assert_eq!(draw(&mut kept, ""), (vec![1, 0], vec![" x".into()]));
    assert_eq!(draw(&mut kept, " x"), (vec![1, 1], vec![" x".into()]));
    assert_eq!(draw(&mut kept, ""), (vec![1, 1], Vec::new()));
}

#[gpui::test]
fn a_card_whose_text_changed_is_coloured_again(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        let first = |spans: Spans| spans.into_iter().find(|(_, style)| style.color.is_some()).map(|(range, _)| range);
        assert_eq!(first(file("stamp", "a.rs", "let a;", cx)), Some(0..3));
        assert_eq!(first(file("stamp", "a.rs", "  let a;", cx)), Some(2..5));
        let of = |text: &str| diff("stamp", &[file_of("a.rs", vec![hunk(&[(DiffLineKind::Add, text)])])], cx);
        assert_eq!(of("let a;").first().cloned().and_then(first), Some(0..3));
        assert_eq!(of("  let a;").first().cloned().and_then(first), Some(2..5));
    });
}
