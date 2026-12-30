//! The tabs as the layout document keeps them (`code_tabs.rs`): written inside their byte budget in one pass, read
//! forgivingly.

use serde_json::{json, Map, Value};

use super::{is_session_id, CodeState, CodeTab, Shelf, CODE_BYTES, MAX_CODE_TABS, MAX_CODE_WORKSPACES};

/// What a workspace takes in the document beside its id and its tabs.
const SHELF_BYTES: usize = 48;

fn shelf_bytes(id: &str) -> usize {
    id.len() + SHELF_BYTES
}

fn tab_bytes(tab: &CodeTab, used: u64) -> usize {
    // And the comma after it.
    tab_value(tab, used).to_string().len() + 1
}

impl CodeState {
    /// How many bytes the whole state takes in the document.
    pub(super) fn bytes(&self) -> usize {
        let shelf =
            |(id, shelf): (&String, &Shelf)| shelf_bytes(id) + shelf.tabs.iter().map(|(tab, used)| tab_bytes(tab, *used)).sum::<usize>();
        self.shelves.iter().map(shelf).sum()
    }

    /// The part of the layout document that keeps this state; `None` when there is nothing to keep. The state is held
    /// inside the budget as it changes; only a shown workspace with very long paths can be over it, and then the tabs
    /// used longest ago are left out, never the one in view.
    pub(crate) fn to_value(&self) -> Option<Value> {
        let shown = self.shown.as_ref()?;
        let left_out = self.left_out(shown);
        let workspaces: Vec<Value> = self
            .shelves
            .iter()
            .map(|(id, shelf)| {
                let kept = shelf.tabs.iter().enumerate().filter(|(index, _)| id != shown || !left_out.contains(index));
                let tabs: Vec<Value> = kept.clone().map(|(_, (tab, used))| tab_value(tab, *used)).collect();
                let active = kept.take_while(|(index, _)| *index < shelf.active).count();
                json!({"id": id, "active": active, "used": shelf.used, "tabs": tabs})
            })
            .collect();
        Some(json!({"shown": shown, "workspaces": workspaces}))
    }

    /// The places of the shown workspace's tabs that do not fit.
    fn left_out(&self, shown: &str) -> Vec<usize> {
        let Some(mut over) = self.bytes().checked_sub(CODE_BYTES + 1).map(|over| over + 1) else { return Vec::new() };
        let Some(shelf) = self.shelves.get(shown) else { return Vec::new() };
        let mut others: Vec<(u64, usize)> =
            shelf.tabs.iter().enumerate().filter(|(i, _)| *i != shelf.active).map(|(i, (_, used))| (*used, i)).collect();
        others.sort_unstable();
        let mut out = Vec::new();
        for (used, index) in others {
            if over == 0 {
                break;
            }
            if let Some((tab, _)) = shelf.tabs.get(index) {
                over = over.saturating_sub(tab_bytes(tab, used));
                out.push(index);
            }
        }
        out
    }

    /// Reads what `to_value` wrote. The text is from disk: what is out of bounds is left out, never a failure.
    pub(crate) fn from_value(value: &Value) -> Self {
        let mut state = Self::default();
        let workspaces = value.get("workspaces").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        for held in workspaces.iter().take(MAX_CODE_WORKSPACES) {
            let Some(id) = held.get("id").and_then(Value::as_str).filter(|id| is_session_id(id)) else { continue };
            let mut shelf = Shelf { used: number(held, "used"), ..Shelf::default() };
            let tabs = held.get("tabs").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            for (tab, used) in tabs.iter().filter_map(read_tab).take(MAX_CODE_TABS) {
                if !shelf.tabs.iter().any(|(held, _)| held.is_file(&tab.root, &tab.path)) {
                    shelf.tabs.push((tab, used));
                }
            }
            shelf.active = usize::try_from(number(held, "active")).unwrap_or(0).min(shelf.tabs.len().saturating_sub(1));
            state.tick = shelf.tabs.iter().map(|(_, used)| *used).chain([state.tick, shelf.used]).max().unwrap_or(0);
            state.shelves.insert(id.to_owned(), shelf);
        }
        // A stored tick near the end would overflow the next one.
        state.tick = state.tick.min(u64::MAX / 2);
        let shown = value.get("shown").and_then(Value::as_str);
        state.shown = shown.filter(|id| state.shelves.contains_key(*id)).map(str::to_owned);
        state.fit();
        state
    }
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn tab_value(tab: &CodeTab, used: u64) -> Value {
    let mut out = Map::new();
    out.insert("path".to_owned(), json!(tab.path));
    out.insert("used".to_owned(), json!(used));
    if !tab.root.is_empty() {
        out.insert("root".to_owned(), json!(tab.root));
    }
    let numbers = [("line", tab.line), ("line_end", tab.line_end), ("scroll", Some(tab.scroll).filter(|line| *line != 0))];
    for (key, value) in numbers {
        if let Some(value) = value {
            out.insert(key.to_owned(), json!(value));
        }
    }
    if tab.source {
        out.insert("source".to_owned(), json!(true));
    }
    if let Some(session) = &tab.session_id {
        out.insert("session_id".to_owned(), json!(session));
    }
    Value::Object(out)
}

fn read_tab(value: &Value) -> Option<(CodeTab, u64)> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let line = |key: &str| value.get(key).and_then(Value::as_u64).and_then(|line| u32::try_from(line).ok());
    let tab = CodeTab {
        root: text("root").unwrap_or_default(),
        path: text("path")?,
        line: line("line"),
        line_end: line("line_end"),
        scroll: line("scroll").unwrap_or(0),
        source: value.get("source").and_then(Value::as_bool).unwrap_or(false),
        session_id: text("session_id").filter(|id| is_session_id(id)),
    };
    tab.is_usable().then(|| (tab, number(value, "used")))
}
