//! Hostile and huge input: nothing panics, the work stays linear, and no `Debug` shows content.

use crate::annotate::{annotate_counted, annotate_text, FILE_REF_LINK};
use crate::detail::*;
use crate::fileref::{find_mentions, parse_file_ref, parse_link_file, split_link};
use crate::item::{Item, Kind};
use crate::row::*;
use crate::subagent::{extract_subagents, SubagentPage};
use crate::time::parse_row_time;
use crate::view::{build_view, fit_storage, Redactor, ViewKind};

/// How much of one message the annotator reads.
const READ: usize = 256 * 1024;

fn adversarial() -> [(&'static str, String, bool); 8] {
    let n = READ;
    [
        ("h-spaces", "H ".repeat(n / 2), true),
        ("open-brackets", "[".repeat(n), true),
        ("open-images", "![".repeat(n / 2), true),
        ("nested-links", "[".repeat(n / 6) + &"](b)".repeat(n / 6), true),
        ("long-url-tail", format!("http://x{}", ")".repeat(n - 8)), true),
        ("lone-angles", "<".repeat(n), false),
        ("open-targets", "[a](b".repeat(n / 5), false),
        ("backtick-mix", "`` ` ".repeat(n / 5), false),
    ]
}

/// Counted steps, not time: a quadratic reader would pass the budget.
#[test]
fn annotating_adversarial_text_stays_linear() {
    for (name, text, within_passes) in adversarial() {
        let (found, steps) = annotate_counted(&text, false);
        let length = i64::try_from(text.len()).unwrap();
        assert!(steps <= 8 * length + 1024, "{name}: {steps} steps");
        if within_passes {
            assert!(steps <= 3 * length && !found.is_some_and(|f| f.truncated), "{name}: {steps} steps");
        }
    }
}

#[test]
fn a_long_link_dense_message_is_read_in_full() {
    let line = "See [the docs](https://example.com/a/very/long/path?with=query) and `internal/app/file.go:12`, \
                then ![img](./out/chart.png) and https://github.com/o/r/pull/7. Nested [**a [b](https://x.test)** c](https://y.test).\n";
    let found = annotate_text(&line.repeat(100), false).unwrap();
    assert!(!found.truncated);
    assert_eq!((found.file_refs.len(), found.links.len(), found.images.len()), (100, 4, 1));
}

/// A repeatable stream of text built from the pieces the readers look for.
struct Noise(u64);

const PIECES: &[&str] = &[
    "a",
    "é",
    "日",
    "\u{0}",
    "\u{1b}[31m",
    "\u{1b}]8;;",
    "\u{7}",
    "\u{9b}",
    "\r",
    "\n",
    "\t",
    " ",
    "\"",
    "\\",
    "\\ud800",
    "{",
    "}",
    "[",
    "]",
    "(",
    ")",
    "<",
    ">",
    "`",
    "```",
    "@",
    ":",
    ",",
    "|",
    "-",
    "+",
    "@@ -1,2 +3 @@",
    "diff --git a/x b/y",
    "--- a",
    "+++ b",
    "http://",
    "https://[::1]:",
    "%",
    "%zz",
    "#",
    "?",
    "=",
    ".",
    "/",
    "..",
    "1",
    "99999999999999999999",
    "1e999",
    "-0",
    "null",
    "true",
    "Error: ",
    "\u{202e}",
    "\u{feff}",
    "&&",
    "\\\n",
    "'",
    "$(",
    "mcp__",
    "__",
    "isError",
];

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % limit as u64).unwrap_or(0)
    }

    fn text(&mut self) -> String {
        let count = self.below(60);
        (0..count).map(|_| PIECES[self.below(PIECES.len())]).collect()
    }

    fn bytes(&mut self) -> Vec<u8> {
        let mut bytes = self.text().into_bytes();
        for _ in 0..self.below(4) {
            let at = self.below(bytes.len() + 1);
            bytes.insert(at, self.next().to_le_bytes()[0]);
        }
        bytes
    }
}

struct Keep;

impl Redactor for Keep {
    fn redact<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        text.into()
    }
}

fn open(item: &RowItem, text: &[u8], input: &[u8]) -> Option<Detail> {
    let detail =
        build_detail(&DetailSource { item, vendor: "claude", text, input, full: true, now: None, redactor: Some(&Keep), budget: 0 });
    if let Some(detail) = &detail {
        let _ = (detail.size(), detail.has_body());
    }
    detail
}

const KINDS: &[Kind] = &[
    Kind::UserMessage,
    Kind::AssistantMessage,
    Kind::Reasoning,
    Kind::ToolCall,
    Kind::FileChange,
    Kind::Approval,
    Kind::Plan,
    Kind::Subagent,
    Kind::Command,
    Kind::Notice,
    Kind::TurnDiff,
    Kind::Unknown,
];

const TOOLS: &[&str] = &["Bash", "Read", "Edit", "Write", "Grep", "Glob", "WebFetch", "Task", "Agent", "TodoWrite", "mcp__a__b", ""];

fn item(noise: &mut Noise, id: usize) -> RowItem {
    let mut item = RowItem {
        id: format!("i{}", noise.below(id + 1)),
        turn_id: format!("t{}", noise.below(3)),
        kind: KINDS[noise.below(KINDS.len())],
        sequence: noise.next(),
        revision: noise.next(),
        streaming: noise.below(2) == 0,
        ..RowItem::default()
    };
    item.meta.tool = TOOLS[noise.below(TOOLS.len())].into();
    item.meta.status = ["running", "failed", "succeeded", "waiting", ""][noise.below(5)].into();
    item.meta.code = ["hook", "compact", "vendor_exit", "status", ""][noise.below(5)].into();
    item.view.title = noise.text();
    item.view.input = noise.text();
    item.view.text = noise.text();
    item
}

#[test]
fn readers_survive_arbitrary_text() {
    let mut noise = Noise(619);
    for _ in 0..20_000 {
        let text = noise.text();
        let _ = annotate_text(&text, false);
        let _ = find_mentions(&text, noise.below(4));
        let _ = strip_ansi(&text);
        let _ = parse_unified_diff(&text, "x");
        let _ = pretty_json(&text);
        let _ = parse_jira_issue(&text);
        let _ = parse_mcp_error("mcp__a__b", "failed", &text);
        let _ = command_title(&text);
        let _ = parse_row_time(&text);
        if let Some(table) = parse_tabular(&text, noise.below(5)) {
            let _ = (table.csv(noise.below(64)), table.json(noise.below(64)));
        }
        for kind in [ViewKind::Text, ViewKind::ToolOutput, ViewKind::Diff] {
            let _ = build_view(kind, &text, &Keep);
        }
        let raw = noise.bytes();
        let limit = i64::try_from(noise.below(32)).unwrap() - 4;
        assert!(fit_storage(&raw, limit).0.len() <= raw.len());
    }
}

#[test]
fn projection_and_details_survive_arbitrary_items() {
    let mut noise = Noise(547);
    for _ in 0..600 {
        let count = noise.below(24);
        let items: Vec<RowItem> = (0..count).map(|id| item(&mut noise, id)).collect();
        let options = ProjectOptions { running: noise.below(2) == 0, partial_turn: noise.below(2) == 0, ..ProjectOptions::default() };
        let _ = project(&items, &options);
        let view = extract_subagents(&items, i64::MIN);
        for run in &view.runs {
            let _ = view.transcript(&run.id, None, SubagentPage { older: true, more: true });
        }
        for one in &items {
            let (text, input) = (noise.bytes(), noise.bytes());
            open(one, &text, &input);
        }
    }
}

#[test]
fn huge_and_deep_input_is_bounded() {
    let mut tool = RowItem { id: "x".into(), kind: Kind::ToolCall, ..RowItem::default() };
    tool.meta.tool = "mcp__a__b".into();
    tool.meta.status = "succeeded".into();
    let nested = "[".repeat(2_000_000) + &"]".repeat(2_000_000);
    let wide = format!("[{{{}}}]", (0..20_000).map(|i| format!("\"c{i}\":{i}")).collect::<Vec<_>>().join(","));
    let long = "x\n".repeat(4_000_000);
    let objects = format!("[{}]", vec![r#"{"a":1,"b":2}"#; 200_000].join(","));
    for text in [nested, wide, long, objects] {
        if let Some(detail) = open(&tool, text.as_bytes(), text.as_bytes()) {
            assert!(detail.size() <= 16 << 20, "{}", detail.size());
        }
        let _ = (parse_jira_issue(&text), pretty_json(&text).map(|p| p.len()));
        assert!(build_view(ViewKind::ToolOutput, &text, &Keep).text.len() <= 64 << 10);
    }
    let continued = "a \\\n".repeat(500_000);
    let _ = command_title(&continued);
    let colors = "\u{1b}[31ma\u{1b}[32mb".repeat(200_000);
    assert!(strip_ansi(&colors).spans.len() <= 20_000);
}

#[test]
fn debug_shows_no_content() {
    const SECRET: &str = "hunter2-SECRET";
    let url = format!("see https://example.com/{SECRET} and `{SECRET}/a.go:1`");
    let mut row = RowItem { id: "x".into(), kind: Kind::ToolCall, ..RowItem::default() };
    row.meta.tool = "Bash".into();
    row.view.text = url.clone();
    row.view.input = format!(r#"{{"command":"echo {SECRET}"}}"#);
    row.view.title = url.clone();
    let mut shown = format!("{row:?}");
    let projection = project(std::slice::from_ref(&row), &ProjectOptions::default());
    shown += &format!("{projection:?}{:?}{:?}", projection.rows, projection.specs);
    shown += &format!("{:?}", extract_subagents(std::slice::from_ref(&row), 0));
    shown += &format!("{:?}", open(&row, url.as_bytes(), row.view.input.as_bytes()));
    shown += &format!("{:?}{:?}", annotate_text(&url, false), build_view(ViewKind::Text, &url, &Keep));
    shown += &format!("{:?}{:?}", find_mentions(&format!("@{SECRET}/a"), 4), strip_ansi(SECRET));
    let mut stored = Item::unsupported_event("i", "s", "t", "");
    if let Some(crate::item::Content::Notice(notice)) = &mut stored.content {
        notice.text = SECRET.into();
    }
    shown += &format!("{stored:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
}

/// Where Go's numbers wrap around or its time layout is lenient (ADR 0010).
#[test]
fn oversized_counts_and_loose_times_are_not_read() {
    let headline = "Context compacted (99999999999999999999 tokens before)";
    let mut notice = RowItem { id: "x".into(), kind: Kind::Notice, ..RowItem::default() };
    notice.meta.code = "compacted".into();
    notice.view.text = headline.into();
    let projection = project(std::slice::from_ref(&notice), &ProjectOptions::default());
    let compacted = projection.specs.get("x").and_then(|spec| spec.detail.compacted.as_ref()).unwrap();
    assert_eq!(compacted.label, headline);
    assert_eq!(format_token_count(i64::MAX), "9223372036854.8M");
    assert!(!format_duration(i64::MAX).starts_with('-'));
    assert!(parse_row_time("2026-01-02T03:04:05Z").is_some());
    assert!(parse_row_time("2026-01-02T3:04:05Z").is_none());
}

#[test]
fn a_link_to_a_file_is_listed_by_its_target() {
    let found = annotate_text("[a](src/a.rs#L4) [b](notes.md:2) [c](https://a.test/b.md) [d](javascript:x.md) [e](#a.md)", false).unwrap();
    let files: Vec<_> =
        found.file_refs.iter().map(|f| (f.kind, f.text.as_str(), f.file.path.as_str(), f.file.line, f.start, f.end)).collect();
    assert_eq!(files, [(FILE_REF_LINK, "src/a.rs#L4", "src/a.rs", 4, 0, 0), (FILE_REF_LINK, "notes.md:2", "notes.md", 2, 0, 0)]);
}

#[test]
fn a_file_right_in_the_home_folder_is_named_and_prose_with_a_tilde_is_not() {
    for (code, path) in [("~/n.md", "~/n.md"), ("~/notes.toml:4", "~/notes.toml")] {
        assert_eq!(parse_file_ref(code).map(|f| f.path), Some(path.to_owned()), "{code}");
    }
    for code in ["~/", "~5.2", "~n.md", "~ /a.md", "~/.bashrc"] {
        assert!(parse_file_ref(code).is_none(), "{code}");
    }
}

#[test]
fn a_link_target_is_split_into_its_path_and_lines() {
    for (target, want) in [
        ("a.rs", ("a.rs", 0, 0)),
        ("a.rs:12", ("a.rs", 12, 0)),
        ("a.rs:12-20", ("a.rs", 12, 20)),
        ("a.rs:12:5", ("a.rs", 12, 0)),
        ("src/a.rs:12:5", ("src/a.rs", 12, 0)),
        ("a.rs:12-20:5", ("a.rs", 12, 20)),
        ("a.rs#L3", ("a.rs", 3, 0)),
        ("a.rs#L3-L9", ("a.rs", 3, 9)),
        ("a.rs:12:5#L3", ("a.rs", 3, 0)),
        ("a.md#setup", ("a.md", 0, 0)),
    ] {
        assert_eq!(split_link(target), want, "{target}");
    }
    let listed = parse_link_file("src/a.rs:12:5").map(|file| (file.path, file.line));
    assert_eq!(listed, Some(("src/a.rs".to_owned(), 12)));
}

#[test]
fn a_link_to_a_file_right_below_the_top_or_home_is_listed_and_the_same_word_in_code_is_not() {
    for target in ["/notes.md", "~/notes.md", "/notes.md#L2"] {
        assert!(parse_link_file(target).is_some(), "{target}");
    }
    for target in ["/help", "/help.", "//host.md", "/", "/.md"] {
        assert!(parse_link_file(target).is_none(), "{target}");
    }
    assert!(parse_file_ref("/notes.md").is_none());
}
