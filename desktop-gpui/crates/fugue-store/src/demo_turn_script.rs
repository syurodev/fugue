//! The scripted turn of the live demo (FUG-643), with no GPUI: what happens and when (`script`), and the rows a host
//! would hold at each point (`DemoHost`). It is the same on every run, so two builds can be compared step by step. The
//! words are made up here, standing in for the host's.

use fugue_hostlink::pb::transcript::{
    TranscriptGroupEntry, TranscriptImageAnnotation, TranscriptKind, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
    TranscriptTextAnnotations, TranscriptWorkGroup,
};
use fugue_hostlink::{DetailBody, DetailLabels, ItemDetail, RowsRequest, RowsWindow, TerminalBody};

use crate::demo_rows::{message, row, thought, words};

/// The first item of the newest window; the older page ends right before it.
const WINDOW_START: u64 = 100;
/// Exchanges in the newest window before the turn, and in the older page: more than a view holds.
const EXCHANGES: u64 = 6;
pub(crate) const SENT: &str = "sent";
const THOUGHT: &str = "thought";
const REPLY: &str = "reply";
const PICTURE: &str = "picture";
const WORK: &str = "work:tool-1";
pub(crate) const IMAGE_PATH: &str = "assets/preview.png";
/// The tool line whose detail the demo's host answers late.
pub(crate) const SLOW_TOOL: &str = "tool-3";
const FAST_TOOL: &str = "tool-2";

/// Where the reader is while the turn runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoReader {
    /// At the end, following it.
    Tail,
    /// At the message they sent, once enough stands below it.
    Sent,
    /// Scrolled up to an earlier exchange before the turn starts.
    Up,
}

impl DemoReader {
    /// `FUGUE_DEMO_TURN`: `tail`, `sent` or `up`.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tail" => Some(Self::Tail),
            "sent" => Some(Self::Sent),
            "up" => Some(Self::Up),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// The host's rows change, and the client is told to read them.
    Host(Vec<Put>),
    /// The text of an item so far.
    Write { id: &'static str, kind: TranscriptKind, text: String },
    /// The host's words about the turn; `None` when it ends.
    Line(Option<&'static str>),
    /// The reader opens a tool line.
    Open(&'static str),
    /// The reader goes to a row, or to the end.
    Go(Option<&'static str>),
    /// The page before the first row is read.
    Older,
}

/// One change of the host's rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Put {
    User(&'static str),
    Thought {
        running: bool,
        text: String,
    },
    /// The work group with this many tool lines.
    Work {
        lines: u64,
        running: bool,
    },
    Picture,
    Reply {
        running: bool,
        text: String,
    },
}

pub(crate) struct Step {
    /// The pause before it.
    pub after_ms: u64,
    pub name: &'static str,
    pub act: Act,
}

const THOUGHT_TEXT: &str = "The list measures a row again when its text grows.\nA row that is not in view keeps its last height.\nSo the jump comes from the end of the list, not from the row.\nI will read the scroller first, then the rows.\nThen I will run the tests.";

fn reply_text() -> String {
    let part = "The view stays where the reader left it. A row that grows below the view changes nothing above it, and a row that grows above it moves the list's own start.\n\n- The end of the list is followed only while the reader is there.\n- A press on a row keeps the pressed line.\n\n```rust\nfn follow(&mut self, change: Change) {\n    self.scroller.remeasure(change.touched);\n}\n```\n\n";
    part.repeat(5)
}

/// `text` as it grows, in `parts` steps that end between words.
fn growing(text: &str, parts: usize) -> Vec<String> {
    let ends: Vec<usize> = text.match_indices(' ').map(|(at, _)| at).chain([text.len()]).collect();
    (1..=parts).map(|n| text[..ends[(n * ends.len() / parts).max(1) - 1]].to_owned()).collect()
}

/// The whole turn, for a reader who is at `reader`.
pub(crate) fn script(reader: DemoReader) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut step = |after_ms, name, act| steps.push(Step { after_ms, name, act });
    let kind = |reasoning| if reasoning { TranscriptKind::Reasoning } else { TranscriptKind::AssistantMessage };
    if reader == DemoReader::Up {
        step(1_000, "reader scrolls up", Act::Go(Some("answer-103")));
    }
    step(1_500, "message sent", Act::Host(vec![Put::User(SENT)]));
    if reader == DemoReader::Tail {
        step(300, "reader at the end", Act::Go(None));
    }
    step(300, "turn starts", Act::Line(Some("Requesting\u{2026}")));
    let thoughts = growing(THOUGHT_TEXT, 12);
    step(700, "thought starts", Act::Host(vec![Put::Thought { running: true, text: thoughts[0].clone() }]));
    for text in &thoughts[1..] {
        step(120, "thought streams", Act::Write { id: THOUGHT, kind: kind(true), text: text.clone() });
    }
    let done = Put::Thought { running: false, text: THOUGHT_TEXT.into() };
    step(400, "work starts", Act::Host(vec![done, Put::Work { lines: 1, running: true }]));
    for lines in 2..=4 {
        step(700, "one line arrives", Act::Host(vec![Put::Work { lines, running: true }]));
    }
    step(900, "ten lines arrive", Act::Host(vec![Put::Work { lines: 14, running: true }]));
    step(1_000, "fast detail opened", Act::Open(FAST_TOOL));
    step(1_200, "slow detail opened", Act::Open(SLOW_TOOL));
    match reader {
        DemoReader::Tail => step(2_000, "reader back at the end", Act::Go(None)),
        DemoReader::Sent => step(2_000, "reader at the sent message", Act::Go(Some(SENT))),
        DemoReader::Up => {}
    }
    step(2_000, "message with an image", Act::Host(vec![Put::Picture]));
    let replies = growing(&reply_text(), 60);
    step(1_500, "reply starts", Act::Host(vec![Put::Reply { running: true, text: replies[0].clone() }]));
    for text in &replies[1..] {
        step(60, "reply streams", Act::Write { id: REPLY, kind: kind(false), text: text.clone() });
    }
    let ended = vec![Put::Work { lines: 14, running: false }, Put::Reply { running: false, text: reply_text() }];
    step(500, "turn ends", Act::Host(ended));
    step(300, "words go", Act::Line(None));
    step(1_500, "older page", Act::Older);
    steps
}

/// The rows of the demo's host, oldest first, and the items they name.
pub(crate) struct DemoHost {
    rows: Vec<TranscriptRowRecord>,
    items: Vec<TranscriptRowItem>,
    /// The last sequence given to a finished item.
    newest: u64,
    /// Grows with every change, as the host's store sequence does.
    changes: u64,
}

fn exchanges(from: u64) -> (Vec<TranscriptRowRecord>, Vec<TranscriptRowItem>) {
    let (mut rows, mut items) = (Vec::new(), Vec::new());
    for n in 0..EXCHANGES {
        let (asked, answered) = (from + 2 * n, from + 2 * n + 1);
        let (user, answer) = (format!("asked-{asked}"), format!("answer-{answered}"));
        items.push(message(&user, asked, words("What does the scroller do when a row grows?", "14:32", true)));
        let text = "It measures the row again and keeps the first row of the view in place.\n\nNothing else in the list is read.";
        items.push(message(&answer, answered, words(text, "14:33", true)));
        rows.push(row(&user, "user", ""));
        rows.push(row(&answer, "assistant", "Sonnet 5.5 \u{00b7} 3.1s"));
    }
    (rows, items)
}

fn tool(n: u64) -> TranscriptRowSpec {
    TranscriptRowSpec {
        verb: "ran".into(),
        label: "Ran".into(),
        object: format!("cargo test -p fugue-store step_{n}"),
        opens: true,
        detail_loading_label: "Loading\u{2026}".into(),
        ..Default::default()
    }
}

fn picture_spec() -> TranscriptRowSpec {
    let image = TranscriptImageAnnotation {
        src: IMAGE_PATH.into(),
        kind: "local".into(),
        local_path: IMAGE_PATH.into(),
        fallback_label: "[image: chart]".into(),
        ..Default::default()
    };
    TranscriptRowSpec {
        verb: "message".into(),
        annotations: Some(TranscriptTextAnnotations { images: vec![image], ..Default::default() }),
        ..Default::default()
    }
}

/// The marks the host puts on the newest turn's rows (FUG-711): it starts at its last message.
fn marked(mut rows: Vec<TranscriptRowRecord>) -> Vec<TranscriptRowRecord> {
    let Some(message) = rows.iter().rposition(|row| row.r#type == "user") else { return rows };
    let waits = message + 1 == rows.len();
    for (at, row) in rows.iter_mut().enumerate().skip(message) {
        row.current_turn = true;
        row.unanswered = waits && at == message;
    }
    rows
}

impl DemoHost {
    pub(crate) fn new() -> Self {
        let (rows, items) = exchanges(WINDOW_START);
        Self { rows, items, newest: WINDOW_START + 2 * EXCHANGES - 1, changes: 1 }
    }

    /// A finished item has a sequence; one still written has none yet, as on the host.
    fn sequence(&mut self, id: &str, running: bool) -> u64 {
        let held = self.items.iter().find(|item| item.item_id == id).map_or(0, |item| item.sequence);
        if running || held > 0 {
            return held;
        }
        self.newest += 1;
        self.newest
    }

    fn item(&mut self, mut item: TranscriptRowItem) {
        match self.items.iter_mut().find(|held| held.item_id == item.item_id) {
            Some(held) => {
                item.revision = held.revision + 1;
                *held = item;
            }
            None => self.items.push(item),
        }
    }

    fn row(&mut self, row: TranscriptRowRecord) {
        match self.rows.iter_mut().find(|held| held.key == row.key) {
            Some(held) => *held = row,
            None => self.rows.push(row),
        }
    }

    pub(crate) fn put(&mut self, put: Put) {
        self.changes += 1;
        match put {
            Put::User(id) => {
                let sequence = self.sequence(id, false);
                self.item(message(id, sequence, words("Why does the view jump at the end of a turn?", "14:40", true)));
                self.row(row(id, "user", ""));
            }
            Put::Thought { running, text } => {
                let sequence = self.sequence(THOUGHT, running);
                let label = if running { "Thinking" } else { "Thought for 2s" };
                self.item(thought(THOUGHT, sequence, label, &text, false, running));
                self.row(row(THOUGHT, "reasoning", ""));
            }
            Put::Work { lines, running } => self.work(lines, running),
            Put::Picture => {
                let sequence = self.sequence(PICTURE, false);
                let text = format!("This is the height of the list over the turn:\n\n![chart]({IMAGE_PATH})");
                let mut item = message(PICTURE, sequence, words(&text, "14:41", true));
                item.spec = Some(picture_spec());
                self.item(item);
                self.row(row(PICTURE, "assistant", ""));
            }
            Put::Reply { running, text } => {
                let sequence = self.sequence(REPLY, running);
                let mut words = words(&text, if running { "" } else { "14:42" }, !running);
                words.streaming = running;
                self.item(message(REPLY, sequence, words));
                self.row(row(REPLY, "assistant", if running { "" } else { "Sonnet 5.5 \u{00b7} 12s" }));
            }
        }
    }

    fn work(&mut self, lines: u64, running: bool) {
        let ids: Vec<String> = (1..=lines).map(|n| format!("tool-{n}")).collect();
        for (n, id) in (1..).zip(&ids) {
            if self.items.iter().all(|item| item.item_id != *id) {
                let sequence = self.sequence(id, false);
                self.item(TranscriptRowItem { item_id: id.clone(), revision: 1, sequence, spec: Some(tool(n)), message: None });
            }
        }
        let entry = |id: &String| TranscriptGroupEntry { key: id.clone(), item_id: id.clone(), ..Default::default() };
        let group = TranscriptWorkGroup {
            header: if running { "Running the tests".into() } else { "Worked for 12s".into() },
            running,
            open_by_default: running,
            entries: ids.iter().map(entry).collect(),
            item_ids: ids,
            ..Default::default()
        };
        self.row(TranscriptRowRecord { key: WORK.into(), r#type: "work".into(), group: Some(group), ..Default::default() });
    }

    /// The host's answer to a read: the older page, or everything from the start of the newest window.
    pub(crate) fn window(&self, request: RowsRequest) -> RowsWindow {
        let older = request.before_sequence > 0;
        let start = if older { WINDOW_START - 2 * EXCHANGES } else { WINDOW_START };
        let (rows, items) = if older { exchanges(start) } else { (marked(self.rows.clone()), self.items.clone()) };
        RowsWindow {
            rows,
            items,
            has_more: !older,
            next_before_sequence: if older { 0 } else { WINDOW_START },
            sequence: self.changes,
            start_sequence: start,
            end_sequence: if older { WINDOW_START - 1 } else { self.newest },
            partial_turn: false,
        }
    }
}

/// What a tool line opens to: taller for the slow one, so what comes late is easy to see.
pub(crate) fn detail(item_id: &str) -> ItemDetail {
    let lines = if item_id == SLOW_TOOL { 14 } else { 6 };
    let output = (1..=lines).map(|n| format!("test step_{n} ... ok")).collect::<Vec<_>>().join("\n");
    ItemDetail {
        item_id: item_id.into(),
        revision: 1,
        content_locked: false,
        locked_note: String::new(),
        title: "Command".into(),
        reason: String::new(),
        labels: DetailLabels { copy: "Copy".into(), copied: "Copied".into(), wrap: "Wrap".into() },
        cut: None,
        input: None,
        body: Some(DetailBody::Terminal(TerminalBody {
            command_prefix: "$ ".into(),
            command: "cargo test -p fugue-store".into(),
            output,
            spans: Vec::new(),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_where_the_reader_is() {
        assert_eq!(DemoReader::parse(" Tail "), Some(DemoReader::Tail));
        assert_eq!(DemoReader::parse("sent"), Some(DemoReader::Sent));
        assert_eq!(DemoReader::parse("up"), Some(DemoReader::Up));
        assert_eq!(DemoReader::parse("1"), None);
    }

    #[test]
    fn a_growing_text_only_grows_and_ends_whole() {
        let parts = growing(THOUGHT_TEXT, 12);
        assert_eq!(parts.len(), 12);
        assert!(parts.windows(2).all(|pair| pair[1].len() > pair[0].len() && pair[1].starts_with(&pair[0])));
        assert_eq!(parts[11], THOUGHT_TEXT);
    }

    #[test]
    fn an_item_gets_its_sequence_when_it_is_done_and_the_older_page_ends_before_the_window() {
        let mut host = DemoHost::new();
        host.put(Put::Reply { running: true, text: "So".into() });
        let sequence = |host: &DemoHost| host.items.iter().find(|item| item.item_id == REPLY).map(|item| (item.sequence, item.revision));
        assert_eq!(sequence(&host), Some((0, 1)));
        host.put(Put::Reply { running: false, text: "So it is.".into() });
        assert_eq!(sequence(&host), Some((WINDOW_START + 2 * EXCHANGES, 2)));
        let (newest, older) = (host.window(RowsRequest::newest()), host.window(RowsRequest::older(WINDOW_START)));
        assert_eq!((newest.has_more, newest.next_before_sequence, older.has_more), (true, WINDOW_START, false));
        assert_eq!(older.end_sequence + 1, newest.start_sequence);
    }
}
