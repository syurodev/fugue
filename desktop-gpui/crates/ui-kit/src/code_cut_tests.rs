use super::*;

/// Letters and digits as base64 has them, with no pair that starts a comment.
fn blob(length: usize) -> String {
    "QmFz+ZTY0/IGRh=dGEg".repeat(length / 19 + 1)
}

/// The whole text as the cut one and what was left out make it up.
fn whole<'a>(text: &'a str, cut: &Cut<'_>) -> Vec<&'a str> {
    let mut last = 0;
    let mut parts = Vec::new();
    for (at, gone) in &cut.gaps {
        parts.push(&text[at + last..at + gone]);
        last = *gone;
    }
    parts
}

#[test]
fn a_text_with_no_long_line_is_parsed_as_it_is() {
    let text = "let a = 1;\n".repeat(1000);
    let cut = cut(&text);
    assert!(matches!(cut.text, Cow::Borrowed(_)) && cut.gaps.is_empty());
    let styles = vec![(0..text.len(), 1)];
    assert_eq!(cut.spread(styles.clone(), 0..text.len()), styles);
    assert_eq!(cut.part(3..9), 3..9);
}

#[test]
fn the_middles_of_long_runs_go_and_nothing_that_bounds_them() {
    let text = format!(
        ".a {{ b: url(data:font/woff2;base64,{0}) }}\n<img src=\"data:image/png;base64,{0}\">\n{{\"k\": \"{0}\"}}\nlast = 1\n",
        blob(100_000)
    );
    let cut = cut(&text);
    assert!(cut.text.len() < 600, "{}", cut.text.len());
    assert_eq!(cut.gaps.len(), 3);
    // Only letters, digits, `+`, `=`, `/`: no quote, bracket or line end, and both sides are letters or digits.
    for part in whole(&text, &cut) {
        assert!(part.bytes().all(of_a_run), "{part:.40}");
    }
    for (at, _) in &cut.gaps {
        let bytes = cut.text.as_bytes();
        assert!(bytes[at - 1].is_ascii_alphanumeric() && bytes[*at].is_ascii_alphanumeric());
    }
    for mark in ['"', '(', ')', '{', '}', '<', '>', '\n'] {
        assert_eq!(cut.text.matches(mark).count(), text.matches(mark).count(), "{mark}");
    }
}

#[test]
fn a_comment_mark_inside_a_run_stays() {
    let half = blob(5000);
    for mark in ["//", "--"] {
        let text = format!("x = {half}{mark}{half} /* open\n");
        let cut = cut(&text);
        assert!(cut.text.len() < 400 && cut.text.contains(mark), "{}", cut.text);
    }
}

#[test]
fn a_long_line_of_short_parts_is_left_whole() {
    let script = "var a=\"b\";function f(c){return c+1}".repeat(2000);
    assert!(matches!(cut(&script).text, Cow::Borrowed(_)));
}

#[test]
fn the_styles_of_the_cut_text_cover_the_whole_one() {
    let text = format!("a \"{}\" b \"{}\" é\n", blob(4000), blob(4000));
    let cut = cut(&text);
    let parsed = cut.text.len();
    // One style a byte of the parsed text, named by its place in it.
    let styles = |part: Range<usize>| part.map(|at| (at..at + 1, at)).collect::<Vec<_>>();
    for range in [0..text.len(), 0..100, 100..200, 3000..3001, 3000..text.len(), 10..5000, text.len() - 3..text.len()] {
        let part = cut.part(range.clone());
        assert!(part.start <= part.end && part.end <= parsed, "{range:?} {part:?}");
        let spread = cut.spread(styles(part), range.clone());
        let mut at = range.start;
        for (run, _) in &spread {
            assert_eq!(run.start, at, "{range:?}");
            at = run.end;
        }
        assert_eq!(at, range.end, "{range:?}");
    }
    // What was left out has the colour of the byte before it.
    let (gap, gone) = cut.gaps[0];
    let spread = cut.spread(styles(0..parsed), 0..text.len());
    assert!(spread.contains(&(gap - 1..gap + gone, gap - 1)));
}

/// Wherever the ends of a run fall among its `+`, `=` and `/`, a cut stands between two letters or digits: no pair
/// that was not there can form.
#[test]
fn both_sides_of_a_cut_are_letters_or_digits_wherever_it_falls() {
    let blob = blob(4000);
    for (from, to) in (0..19).flat_map(|from| (0..19).map(move |to| (from, to))) {
        let text = format!("x = \"{}\";\n", &blob[from..blob.len() - to]);
        let cut = cut(&text);
        let (bytes, gaps) = (cut.text.as_bytes(), &cut.gaps);
        assert!(!gaps.is_empty());
        for (at, _) in gaps {
            assert!(bytes[at - 1].is_ascii_alphanumeric() && bytes[*at].is_ascii_alphanumeric(), "{from} {to}");
        }
    }
}
