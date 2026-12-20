//! Deterministic synthetic transcript: the same seed always yields the same 10,000 items, so every
//! measurement runs against identical content.

use std::sync::Arc;

use gpui::SharedString;

use crate::items::{Diff, DiffLine, DiffOp, Item, Kind, Tool, ToolIcon};

pub const SEED: u64 = 0xF06E_2026;

/// xorshift64*: small, fast and dependency free; statistical quality is irrelevant here.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len())]
    }
}

/// Relative weights of each item kind. A live session is mostly tool rows; the history mix has more prose.
#[derive(Clone, Copy)]
pub enum Mix {
    History,
    Live,
}

const OPENERS: [&str; 10] = [
    "I read the module and the call sites first.",
    "The failure comes from the retry path, not the parser.",
    "Tiếng Việt có dấu đi qua đường này nguyên vẹn, kể cả \"người\", \"được\" và \"ước\".",
    "That matches what the Host API returns for a closed session.",
    "Here is what I found while tracing the request.",
    "The fix is small, but it touches three files.",
    "I kept the public signature and changed only the internals.",
    "Cấu hình này được đọc một lần khi khởi động, nên đổi xong cần mở lại phiên.",
    "Before changing anything I want to confirm the order of events.",
    "The store already has the field; it was never wired to the view.",
];
const MIDDLES: [&str; 8] = [
    "`SessionStore::load` returns early when the cursor is stale, so `apply_delta` never runs.",
    "See [the design note](https://example.com/design/transcript) for why rows are measured lazily.",
    "The watcher debounces by 80 ms, which is why `flush()` looked like it did nothing.",
    "Nothing here allocates per frame; the cache is keyed by `item.id`.",
    "Kết quả được lưu vào `~/.cache/fugue/index.db` và chỉ ghi lại khi nội dung thay đổi.",
    "The token budget is checked in `Planner::next_step` before the tool call is issued.",
    "Both branches end in `Ok(())`, so the caller cannot tell them apart.",
    "The migration is idempotent: running it twice leaves the schema unchanged.",
];
const BULLETS: [&str; 8] = [
    "Add a guard for the empty cursor",
    "Move the retry budget into `Config`",
    "Log the session id on every failure",
    "Keep the old field for one release",
    "Cover the closed-session case",
    "Rename `flush` to `commit_pending`",
    "Drop the unused `legacy_mode` flag",
    "Document the 80 ms debounce",
];
const USER: [&str; 12] = [
    "Why does the session list not refresh after I close a tab?",
    "Can you add a retry with backoff to the fetch in the sync worker?",
    "Please keep the diff small, I only want the failing case fixed.",
    "Gõ tiếng Việt có dấu trong ô soạn thảo bị mất chữ, bạn xem giúp mình nhé.",
    "What does `apply_delta` do when the cursor is stale?",
    "Run the tests for the store package and tell me what fails.",
    "Rename the field everywhere, including the docs.",
    "Is it safe to drop the legacy flag now?",
    "Explain the difference between the two caches.",
    "Looks good. Ship it.",
    "Hãy giải thích vì sao danh sách này cuộn chậm khi có hàng nghìn mục.",
    "Show me the call graph for `flush`.",
];
const TOOLS: [(ToolIcon, &str, &str); 8] = [
    (ToolIcon::File, "Read", "internal/session/store.go"),
    (ToolIcon::File, "Read", "desktop/src/renderer/agentui/adapter.ts"),
    (ToolIcon::Search, "Grep", "\"apply_delta\" in internal/"),
    (ToolIcon::Search, "Glob", "**/*_test.go"),
    (ToolIcon::Terminal, "Bash", "go test ./internal/session/..."),
    (ToolIcon::Terminal, "Bash", "git status --short"),
    (ToolIcon::Edit, "Edit", "internal/session/store.go"),
    (ToolIcon::Edit, "Write", "docs/notes/transcript.md"),
];
const SNIPPETS: [(&str, &str); 5] = [
    ("rust", "fn apply_delta(store: &mut Store, delta: &Delta) -> Result<(), Error> {\n    if store.cursor != delta.base {\n        return Err(Error::StaleCursor(delta.base));\n    }\n    store.items.extend(delta.items.iter().cloned());\n    store.cursor = delta.next;\n    Ok(())\n}"),
    ("go", "func (s *Store) Load(ctx context.Context, id string) (*Session, error) {\n\trow, err := s.db.QueryRowContext(ctx, queryByID, id).Scan()\n\tif err != nil {\n\t\treturn nil, fmt.Errorf(\"load %s: %w\", id, err)\n\t}\n\treturn decode(row), nil\n}"),
    ("typescript", "export function useTranscript(id: string): Item[] {\n  const [items, setItems] = useState<Item[]>([]);\n  useEffect(() => subscribe(id, (delta) => setItems((prev) => prev.concat(delta))), [id]);\n  return items;\n}"),
    ("bash", "set -euo pipefail\nfor pkg in $(go list ./internal/...); do\n  go test \"$pkg\" -run Session -count=1\ndone"),
    ("python", "def window(items, size):\n    \"\"\"Yield overlapping windows of `size` items.\"\"\"\n    for start in range(0, len(items) - size + 1):\n        yield items[start:start + size]"),
];
const DIFF_PATHS: [&str; 3] = ["internal/session/store.go", "desktop/src/renderer/agentui/adapter.ts", "src/transcript/view.rs"];

pub struct Generator {
    rng: Rng,
    next_id: u64,
}

impl Generator {
    pub fn new() -> Self {
        Self { rng: Rng(SEED), next_id: 0 }
    }

    /// A generator whose history differs with `key`, so two demo sessions do not show the same transcript.
    pub fn for_key(key: &str) -> Self {
        // FNV-1a over the key, mixed into the seed; the state of xorshift must not be zero.
        let hash = key.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3));
        Self { rng: Rng((SEED ^ hash).max(1)), next_id: 0 }
    }

    pub fn history(&mut self, count: usize) -> Vec<Item> {
        (0..count).map(|_| self.next(Mix::History)).collect()
    }

    pub fn user(&mut self, text: String) -> Item {
        self.item(Kind::User(text.into()))
    }

    /// One diff item of `lines` lines (one hunk of mixed context, additions and removals), for the full-load state.
    pub fn large_diff(&mut self, lines: usize) -> Item {
        let mut body = vec![DiffLine { op: DiffOp::Hunk, text: format!("@@ -1,{lines} +1,{lines} @@ fn apply_delta").into() }];
        let (mut added, mut removed) = (0, 0);
        for n in 0..lines {
            let (op, sign) = match self.rng.below(4) {
                0 => (DiffOp::Add, "+"),
                1 => (DiffOp::Remove, "-"),
                _ => (DiffOp::Context, " "),
            };
            match op {
                DiffOp::Add => added += 1,
                DiffOp::Remove => removed += 1,
                _ => {}
            }
            body.push(DiffLine { op, text: format!("{sign} let value_{n} = store.read(cursor + {n}).unwrap_or_default();").into() });
        }
        let diff = Diff { path: "internal/session/store.go".into(), added, removed, lines: body };
        self.item(Kind::Diff(Arc::new(diff)))
    }

    pub fn next(&mut self, mix: Mix) -> Item {
        let roll = self.rng.below(100);
        let (user, assistant, tool, code) = match mix {
            Mix::History => (14, 40, 22, 8),
            Mix::Live => (3, 12, 55, 10),
        };
        let kind = if roll < user {
            Kind::User(self.rng.pick(&USER).into())
        } else if roll < user + assistant {
            Kind::Assistant(self.assistant().into())
        } else if roll < user + assistant + tool {
            self.tool()
        } else if roll < user + assistant + tool + code {
            let (lang, body) = SNIPPETS[self.rng.below(SNIPPETS.len())];
            Kind::Code(format!("```{lang}\n{body}\n```").into())
        } else {
            self.diff()
        };
        self.item(kind)
    }

    fn item(&mut self, kind: Kind) -> Item {
        self.next_id += 1;
        Item { id: self.next_id, kind }
    }

    fn assistant(&mut self) -> String {
        let mut out = String::new();
        out.push_str(self.rng.pick(&OPENERS));
        out.push(' ');
        out.push_str(self.rng.pick(&MIDDLES));
        for _ in 0..self.rng.below(3) {
            out.push_str("\n\n");
            out.push_str(self.rng.pick(&MIDDLES));
            out.push(' ');
            out.push_str(self.rng.pick(&OPENERS));
        }
        match self.rng.below(10) {
            0..=3 => {
                out.push_str("\n\nWhat I would change:\n\n");
                for n in 0..2 + self.rng.below(3) {
                    out.push_str(&format!("{}. {}\n", n + 1, self.rng.pick(&BULLETS)));
                }
            }
            4..=5 => {
                out.push_str("\n\n");
                for _ in 0..2 + self.rng.below(3) {
                    out.push_str(&format!("- {}\n", self.rng.pick(&BULLETS)));
                }
            }
            6 => out.push_str(
                "\n\n| Cache | Keyed by | Evicted |\n| --- | --- | --- |\n| parse | `item.id` | when the row scrolls away |\n| layout | `(id, width)` | on resize |\n| highlight | `(lang, hash)` | never |\n",
            ),
            7 => {
                let (lang, body) = SNIPPETS[self.rng.below(SNIPPETS.len())];
                out.push_str(&format!("\n\n```{lang}\n{body}\n```\n"));
            }
            _ => {}
        }
        out.truncate(out.trim_end().len());
        out
    }

    fn tool(&mut self) -> Kind {
        let (icon, label, detail) = TOOLS[self.rng.below(TOOLS.len())];
        let lines = 3 + self.rng.below(8);
        let output = (0..lines).map(|n| format!("{label} output line {} of {lines}", n + 1)).collect::<Vec<_>>().join("\n");
        Kind::Tool(Arc::new(Tool { icon, label: label.into(), detail: detail.into(), output: output.into() }))
    }

    fn diff(&mut self) -> Kind {
        let path = self.rng.pick(&DIFF_PATHS);
        let mut lines =
            vec![DiffLine { op: DiffOp::Hunk, text: format!("@@ -{0},7 +{0},8 @@ fn apply_delta", 20 + self.rng.below(200)).into() }];
        let mut push = |op, text: &str| lines.push(DiffLine { op, text: SharedString::from(text.to_owned()) });
        push(DiffOp::Context, "    let cursor = store.cursor;");
        push(DiffOp::Remove, "    if cursor != delta.base { return; }");
        push(DiffOp::Add, "    if cursor != delta.base {");
        push(DiffOp::Add, "        return Err(Error::StaleCursor(delta.base));");
        push(DiffOp::Add, "    }");
        push(DiffOp::Context, "    store.items.extend(delta.items);");
        let (added, removed) = (3, 1);
        Kind::Diff(Arc::new(Diff { path: (*path).into(), added, removed, lines }))
    }
}

/// Byte offsets where each whitespace-separated token ends, so a streamed reply can be cut on a token.
pub fn token_ends(text: &str) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut in_token = false;
    for (i, c) in text.char_indices() {
        match (c.is_whitespace(), in_token) {
            (true, true) => {
                ends.push(i);
                in_token = false;
            }
            (false, false) => in_token = true,
            _ => {}
        }
    }
    if in_token {
        ends.push(text.len());
    }
    ends
}
