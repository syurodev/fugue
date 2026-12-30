//! The words of the tools Fugue gives a session itself: a row says what was done, not the tool's
//! name. The opened row still names the tool, over its arguments.

use super::item::{first, one_line, RowItem};
use crate::json::Value;

/// The first line of a `fugue_view_image` result that shows a region: this, then the file's name.
const VIEWED_FILE: &str = "File: ";

/// How one of these calls reads.
pub(crate) struct Own {
    /// The tool as the vendor names it.
    pub name: &'static str,
    pub label: &'static str,
    pub object: String,
}

/// Tool, label, label while it runs, and the object when the call names none.
const OWN: [(&str, &str, &str, &str); 5] = [
    ("mcp__fugue__fugue_view_image", "Looked at", "Looking at", "an image"),
    ("mcp__fugue__fugue_memory_overview", "Read memory", "Reading memory", "overview"),
    ("mcp__fugue__fugue_memory_search", "Searched memory", "Searching memory", "entries"),
    ("mcp__fugue__fugue_memory_get", "Read memory", "Reading memory", "an entry"),
    ("mcp__fugue__fugue_memory_write", "Changed memory", "Changing memory", "an entry"),
];

/// `None` for every tool that is not one of Fugue's.
pub(crate) fn own_tool(item: &RowItem) -> Option<Own> {
    let (name, done, running, unnamed) = OWN.into_iter().find(|(name, ..)| *name == item.meta.tool)?;
    let input = Value::decoded(&item.view.input);
    let field = |key| input.as_ref().and_then(|input| input.get(key)).and_then(Value::string).unwrap_or_default();
    // The call of an image names only its id: the name of the file comes back with the result.
    let file = item.view.text.strip_prefix(VIEWED_FILE).and_then(|rest| rest.lines().next()).unwrap_or_default();
    let named = match name {
        "mcp__fugue__fugue_view_image" => one_line(file),
        "mcp__fugue__fugue_memory_search" => one_line(&field("query")),
        _ => one_line(&field("label")),
    };
    let label = if item.is_running() { running } else { done };
    Some(Own { name, label, object: first(&[&named, unnamed]) })
}
