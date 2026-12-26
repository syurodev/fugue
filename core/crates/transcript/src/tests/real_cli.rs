//! What the first trial with the real CLI showed in the rows (FUG-660).

use serde_json::json;

use crate::item::Kind;
use crate::row::{project, ProjectOptions, RowItem};
use crate::view::FileSummary;

fn item(id: &str, kind: Kind) -> RowItem {
    RowItem { id: id.into(), turn_id: "turn-1".into(), kind, ..RowItem::default() }
}

/// An edit as the adapter records it: the call, and the change it made as an item of its own. The
/// change names the file in its header, which need not be the path of the call.
fn edit(id: &str, path: &str) -> [RowItem; 2] {
    let mut call = item(id, Kind::ToolCall);
    call.meta.tool = "Edit".into();
    call.meta.status = "succeeded".into();
    call.view.input = json!({ "file_path": path }).to_string();
    let mut change = item(&format!("{id}-file"), Kind::FileChange);
    change.meta.change_kind = "modify".into();
    change.view.files = vec![FileSummary { header: path.rsplit('/').next().unwrap_or(path).into(), added: 1, removed: 1 }];
    [call, change]
}

fn printed(items: &[RowItem]) -> String {
    serde_json::to_string(&project(items, &ProjectOptions::default())).unwrap()
}

#[test]
fn a_fold_of_edits_counts_the_files() {
    let edits = |paths: [&str; 2]| printed(&[edit("toolu_1", paths[0]), edit("toolu_2", paths[1])].concat());
    let two = edits(["/w/a/notes.md", "/w/b/notes.md"]);
    assert!(two.contains("Edited 2 files"), "{two}");
    let same = edits(["/w/notes.md", "/w/notes.md"]);
    assert!(same.contains("Edited 1 file\""), "{same}");
}

#[test]
fn an_answer_of_the_cli_itself_puts_no_model_in_the_footer() {
    let mut said = item("m-1", Kind::AssistantMessage);
    said.meta.model = "<synthetic>".into();
    said.view.text = "Context usage".into();
    let mut used = item("u-1", Kind::Usage);
    used.meta.input_tokens = 10;
    let mut asked = item("q-1", Kind::UserMessage);
    asked.view.text = "/context".into();
    let rows = printed(&[asked, said, used]);
    assert!(rows.contains("tokens") && !rows.contains("synthetic"), "{rows}");
}

#[test]
fn a_turn_the_vendor_started_names_no_duration() {
    let footer = |origin: &str| {
        let start = std::time::SystemTime::UNIX_EPOCH;
        let mut said = item("m-1", Kind::AssistantMessage);
        said.meta.model = "model-1".into();
        said.view.text = "The command finished.".into();
        said.turn_origin = origin.into();
        said.created_at = Some(start);
        said.updated_at = Some(start + std::time::Duration::from_millis(47));
        printed(&[said])
    };
    assert!(footer("").contains("47ms") || footer("").contains("47 ms"), "{}", footer(""));
    let vendor = footer("vendor");
    assert!(vendor.contains("model-1") && !vendor.contains("47"), "{vendor}");
}

/// A call the next host settled after a crash says nothing about how long the turn worked
/// (FUG-665).
#[test]
fn a_turn_whose_end_was_lost_names_no_duration() {
    let start = std::time::SystemTime::UNIX_EPOCH;
    let after = |millis| Some(start + std::time::Duration::from_millis(millis));
    let footer = |status: &str| {
        let mut said = item("m-1", Kind::AssistantMessage);
        said.meta.model = "model-1".into();
        said.view.text = "Running it.".into();
        (said.created_at, said.updated_at) = (Some(start), after(47));
        let mut call = item("toolu_1", Kind::ToolCall);
        call.meta.tool = "Bash".into();
        call.meta.status = status.into();
        (call.created_at, call.updated_at) = (after(47), after(3_600_000));
        printed(&[said, call])
    };
    assert!(footer("succeeded").contains("60m"), "{}", footer("succeeded"));
    let lost = footer("unknown");
    assert!(lost.contains("model-1") && !lost.contains("60m") && !lost.contains("Worked for"), "{lost}");
}

#[test]
fn a_subagent_shows_what_it_was_told_to_do() {
    let prompt = |prompt: &str| {
        let mut run = item("toolu_a", Kind::Subagent);
        run.view.input = "slow job".into();
        run.view.prompt = prompt.into();
        let items = [run];
        let view = crate::subagent::extract_subagents(&items, 0);
        view.runs.first().map(|run| run.prompt.clone()).unwrap()
    };
    assert_eq!(prompt("wait, then list the files"), "wait, then list the files");
    // An item stored before the prompt was kept.
    assert_eq!(prompt(""), "slow job");
}
