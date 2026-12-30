use fugue_store::{TranscriptFileRefAnnotation, TranscriptLinkAnnotation, TranscriptRowSpec, TranscriptTextAnnotations};

use super::*;

fn code(source: &str, text: &str, line: u64) -> TranscriptFileRefAnnotation {
    let start = source.find(text).unwrap_or_default();
    TranscriptFileRefAnnotation {
        kind: "code".into(),
        start: start as u32,
        end: (start + text.len()) as u32,
        text: text.into(),
        path: text.split(':').next().unwrap_or_default().into(),
        line,
        ..Default::default()
    }
}

fn private(number: usize) -> String {
    format!("{}{number}", *SCHEME)
}

fn spec(file_refs: Vec<TranscriptFileRefAnnotation>, links: &[&str]) -> TranscriptRowSpec {
    let links = links.iter().map(|url| TranscriptLinkAnnotation { url: (*url).into(), ..Default::default() }).collect();
    TranscriptRowSpec { annotations: Some(TranscriptTextAnnotations { file_refs, links, ..Default::default() }), ..Default::default() }
}

#[test]
fn a_listed_code_span_becomes_a_link_and_leads_to_its_file() {
    let source = "See `src/a.rs:12` and `` b.md `` but not `c.rs`.";
    let spec = spec(vec![code(source, "src/a.rs:12", 12), code(source, "b.md", 0)], &[]);
    let linked = linked(source, &spec).unwrap();
    assert_eq!(linked, format!("See [`src/a.rs:12`]({0}0) and [`` b.md ``]({0}1) but not `c.rs`.", *SCHEME));
    let first = target(&spec, &private(0)).unwrap();
    assert_eq!(first.label(), "src/a.rs:12");
    assert!(target(&spec, &private(1)).unwrap().line.is_none());
    assert!(target(&spec, &private(2)).is_none() && target(&spec, "c.rs").is_none());
}

#[test]
fn a_range_of_another_text_and_a_span_inside_a_link_stay_as_they_are() {
    let source = "[see `a.rs`](https://a.test) here";
    let in_words = spec(vec![code(source, "a.rs", 0)], &["https://a.test"]);
    assert!(linked(source, &in_words).is_none());
    let stale = spec(vec![code("see `b.rs`", "b.rs", 0)], &[]);
    assert!(linked("see `z.rs`", &stale).is_none());
    // Not a code span at all: the range is right but nothing closes it.
    assert!(linked("see `b.rs", &stale).is_none());
}

#[test]
fn a_link_that_names_a_file_opens_it_and_no_message_writes_the_private_scheme() {
    let link =
        TranscriptFileRefAnnotation { kind: "link".into(), text: "docs/a.md".into(), path: "docs/a.md".into(), ..Default::default() };
    let spec = spec(vec![code("`x.rs`", "x.rs", 0), link], &["docs/a.md", "fugue-file:0"]);
    assert_eq!(target(&spec, "docs/a.md").unwrap().path, "docs/a.md");
    assert!(target(&spec, "fugue-file:0").is_none(), "what a message can write is not the scheme");
    assert!(target(&spec, "other.md").is_none() && target(&TranscriptRowSpec::default(), "docs/a.md").is_none());
}

#[test]
fn a_span_in_a_code_block_of_any_shape_is_left_alone() {
    for source in ["- item\n\n    ```\n    cat `a.rs`\n    ```\n", "Text.\n\n    cat `a.rs`\n", "> ```\n> cat `a.rs`\n> ```\n"] {
        assert_eq!(linked(source, &spec(vec![code(source, "a.rs", 0)], &[])), None, "{source}");
    }
}

#[test]
fn a_bang_stays_a_bang_and_a_link_over_two_lines_holds_no_other() {
    let source = "careful!`a.rs`";
    assert_eq!(linked(source, &spec(vec![code(source, "a.rs", 0)], &[])).unwrap(), format!("careful\\![`a.rs`]({})", private(0)));
    let source = "[see the\n`a.rs` file](https://a.test)";
    assert_eq!(linked(source, &spec(vec![code(source, "a.rs", 0)], &["https://a.test"])), None);
}

#[test]
fn a_bang_before_a_listed_span_draws_no_image() {
    for source in ["careful!`a.rs`", "careful\\\\!`a.rs`", "careful\\!`a.rs`"] {
        let linked = linked(source, &spec(vec![code(source, "a.rs", 0)], &[])).unwrap();
        assert!(crate::parts::of(&linked).is_none(), "{linked}");
    }
}

#[test]
fn a_name_behind_a_link_goes_with_its_file_unless_a_line_does() {
    let link = |text: &str, line| TranscriptFileRefAnnotation {
        kind: "link".into(),
        text: text.into(),
        path: "docs/guide.md".into(),
        line,
        ..Default::default()
    };
    let long = format!("docs/guide.md#{}", "a".repeat(NAMED));
    let files =
        vec![link("docs/guide.md#The%20Cache", 0), link("docs/guide.md:12#the-cache", 12), link(&long, 0), link("docs/guide.md", 0)];
    let spec = spec(files, &[]);
    let anchor = |url: &str| target(&spec, url).unwrap().anchor;
    assert_eq!(anchor("docs/guide.md#The%20Cache").as_deref(), Some("the cache"));
    assert_eq!(anchor("docs/guide.md:12#the-cache"), None);
    assert_eq!(anchor(&long), None);
    assert_eq!(anchor("docs/guide.md"), None);
    // A code span is read as a file and lines: a `#` in its text is none of a name.
    let mut span = code("`a#b.md`", "a#b.md", 0);
    span.path = "a#b.md".into();
    let spec = self::spec(vec![span], &[]);
    assert_eq!(target(&spec, &private(0)).unwrap().anchor, None);
}

#[test]
fn a_text_that_would_hold_the_ui_keeps_its_plain_spans_and_one_read_is_read_once() {
    let listed = |source: &str| spec(vec![code(source, "a.rs", 0)], &[]);
    let long = format!("`a.rs` {}", "w".repeat(COST));
    assert_eq!(linked(&long, &listed(&long)), None, "too long");
    for unit in ["a\n", "*a", "[", "|a"] {
        let heavy = format!("`a.rs` {}", unit.repeat(COST / HEAVY));
        assert_eq!(linked(&heavy, &listed(&heavy)), None, "{unit:?}");
    }
    let plain = format!("`a.rs` {}", "w".repeat(COST / 2));
    let spec = listed(&plain);
    crate::depth::PARSES.set(0);
    let first = linked(&plain, &spec);
    assert!(first.is_some());
    assert_eq!(linked(&plain, &spec), first);
    assert_eq!(crate::depth::PARSES.get(), 1);
}
