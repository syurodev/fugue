//! The demo of diagrams (FUG-701): `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1 FUGUE_DEMO_DIAGRAMS=1`. A flowchart, a sequence, a
//! mindmap, a source that cannot be drawn and one still being written. `FUGUE_DEMO_SKELETON=1` holds every drawing, so
//! the skeletons stay. `FUGUE_DEMO_DIAGRAM_SET` shows another set: `wide`, `large` (three large ones), `many`
//! (fifty), `failed` (a long one that cannot be drawn) or `above` (one over a long text), for measurements.

use fugue_hostlink::RowsWindow;

use crate::demo_rows::{message, row, words};

const FLOWCHART: &str = "A message to the vault:\n\n```mermaid\nflowchart LR\n  A[Message] --> B{Vault unlocked?}\n  B -- yes --> C[Send]\n  B -- no --> D[Hold]\n```\n";
const SEQUENCE: &str = "The order of a Stop:\n\n```mermaid\nsequenceDiagram\n  autonumber\n  App->>Host: Stop\n  Host->>CLI: interrupt\n  Note over CLI: ends the turn\n  CLI-->>Host: result\n  Host-->>App: stopped\n```\n";
const MINDMAP: &str = "```mermaid\nmindmap\n  root((Fugue))\n    Host\n      Vault\n      Transcript\n    App\n      Ghi ch\u{fa} ti\u{1ebf}ng Vi\u{1ec7}t\n```\n";
const BROKEN: &str = "```mermaid\nflowchart TD\n  A[unclosed\n```\n";
const OPEN: &str = "Still writing:\n\n```mermaid\nflowchart TD\n  Start --> ";

fn fence(source: String) -> String {
    format!("```mermaid\n{source}```\n")
}

/// A chain of `steps` boxes, drawn `direction`; `name` makes each diagram its own.
fn chain(direction: &str, name: usize, steps: usize) -> String {
    let lines: String = (0..steps).map(|n| format!("  s{n}[Step {name}.{n}] --> s{}\n", n + 1)).collect();
    fence(format!("flowchart {direction}\n{lines}"))
}

fn texts() -> Vec<String> {
    match std::env::var("FUGUE_DEMO_DIAGRAM_SET").as_deref() {
        Ok("wide") => vec![chain("LR", 1, 24)],
        Ok("large") => (1..=3).map(|name| chain("LR", name, 60)).collect(),
        Ok("many") => (1..=50).map(|name| chain("LR", name, 3)).collect(),
        Ok("failed") => vec![chain("TD", 1, 80).replace("  s79[", "  s79[unclosed\n  s79[")],
        Ok("above") => vec![chain("LR", 1, 3), "A line of text.\n\n".repeat(120)],
        _ => [FLOWCHART, SEQUENCE, MINDMAP, BROKEN, OPEN].map(str::to_owned).to_vec(),
    }
}

pub(crate) fn window() -> RowsWindow {
    let texts = texts();
    let mut rows = vec![row("u1", "user", "")];
    let mut items = vec![message("u1", 1, words("Draw how a message and a Stop go.", "14:32", true))];
    for (at, text) in texts.iter().enumerate() {
        let id = format!("a{at}");
        rows.push(row(&id, "assistant", ""));
        items.push(message(&id, at as u64 + 2, words(text, "14:32", true)));
    }
    let sequence = items.len() as u64;
    RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence,
        start_sequence: 1,
        end_sequence: sequence,
        partial_turn: false,
    }
}
