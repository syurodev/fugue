//! The tools Fugue gives a session read as words, and the opened row still names the tool.

use crate::detail::{build_detail, Detail, DetailSource};
use crate::item::Kind;
use crate::row::{inspect_row, RowItem, RowMeta, RowView};

const VIEW: &str = "mcp__fugue__fugue_view_image";

fn call(tool: &str, status: &str, input: &str, text: &str) -> RowItem {
    RowItem {
        kind: Kind::ToolCall,
        meta: RowMeta { tool: tool.to_owned(), status: status.to_owned(), ..RowMeta::default() },
        view: RowView { input: input.to_owned(), text: text.to_owned(), title: tool.to_owned(), ..RowView::default() },
        ..RowItem::default()
    }
}

fn row(item: &RowItem) -> (String, String) {
    let spec = inspect_row(item);
    (spec.label, spec.object)
}

#[test]
fn the_row_says_what_was_done_and_never_the_tool_name() {
    let shown = "File: design.png\nImage img-1, 3544x7900 pixels.";
    let area = r#"{"id":"img-1","x":0,"y":0,"width":10,"height":10}"#;
    let cases = [
        (call(VIEW, "succeeded", area, shown), "Looked at", "design.png"),
        (call(VIEW, "running", area, ""), "Looking at", "an image"),
        (call(VIEW, "failed", area, "there is no image with that id in this session"), "Looked at", "an image"),
        (call("mcp__fugue__fugue_memory_overview", "succeeded", "{}", "- a"), "Read memory", "overview"),
        (call("mcp__fugue__fugue_memory_search", "running", r#"{"query":"gateway"}"#, ""), "Searching memory", "gateway"),
        (call("mcp__fugue__fugue_memory_get", "succeeded", r#"{"label":"build"}"#, ""), "Read memory", "build"),
        (call("mcp__fugue__fugue_memory_write", "succeeded", r#"{"op":"invalidate","id":"m1"}"#, ""), "Changed memory", "an entry"),
    ];
    for (item, label, object) in cases {
        assert_eq!(row(&item), (label.to_owned(), object.to_owned()), "{}", item.meta.tool);
    }
    // Another server's tool of the same name is not Fugue's.
    assert_eq!(row(&call("mcp__other__fugue_view_image", "succeeded", area, shown)).0, "Called");
}

fn opened(item: &RowItem) -> Detail {
    let source = DetailSource {
        item,
        vendor: "claude",
        text: item.view.text.as_bytes(),
        input: item.view.input.as_bytes(),
        full: false,
        now: None,
        redactor: None,
        budget: 0,
    };
    let Some(detail) = build_detail(&source) else { panic!("no detail") };
    detail
}

#[test]
fn the_opened_row_names_the_tool_over_its_arguments() {
    let detail = opened(&call(VIEW, "succeeded", r#"{"id":"img-1"}"#, "File: design.png"));
    let Some(input) = detail.input else { panic!("no input block") };
    assert_eq!(input.label, VIEW);
    assert!(input.text.contains("img-1"), "{}", input.text);
    assert_eq!(detail.text.map(|text| text.text), Some("File: design.png".to_owned()));
}

#[test]
fn a_running_call_has_its_arguments_and_no_empty_output() {
    let detail = opened(&call(VIEW, "running", r#"{"id":"img-1"}"#, ""));
    assert!(detail.input.is_none());
    let body: Vec<_> = [detail.text, detail.json].into_iter().flatten().map(|body| (body.label, body.text.contains("img-1"))).collect();
    assert_eq!(body, [(VIEW, true)]);
}
