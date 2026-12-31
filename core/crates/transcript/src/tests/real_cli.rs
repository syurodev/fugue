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

fn answer(id: &str, task: &str, millis: u64) -> RowItem {
    let at = Some(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(millis));
    let mut said = item(id, Kind::AssistantMessage);
    said.meta.model = if task.is_empty() { "lead-model" } else { "agent-model" }.into();
    said.meta.task_id = task.into();
    said.view.text = "STARTED".into();
    (said.created_at, said.updated_at) = (at, at);
    said
}

fn footers(items: &[RowItem]) -> Vec<(String, String)> {
    let rows = project(items, &ProjectOptions::default()).rows;
    rows.into_iter().filter(|row| !row.footer.is_empty()).map(|row| (row.item_id, row.footer)).collect()
}

/// A background subagent reports after the lead's answer, in the same turn, and the host may add a
/// notice much later (FUG-665).
#[test]
fn the_footer_is_of_the_lead_alone() {
    let mut asked = item("q-1", Kind::UserMessage);
    asked.view.text = "Start a subagent".into();
    asked.created_at = Some(std::time::SystemTime::UNIX_EPOCH);
    let lead = [asked, answer("m-1", "", 4_000)];
    let expected = vec![("m-1".to_owned(), "lead-model \u{b7} 4s".to_owned())];
    assert_eq!(footers(&lead), expected);

    let mut run = item("toolu_a", Kind::Subagent);
    run.meta.task_id = "task-1".into();
    let said = answer("m-2", "toolu_a", 20_000);
    let mut call = item("toolu_1", Kind::ToolCall);
    call.meta.task_id = "toolu_a".into();
    call.meta.status = "running".into();
    call.streaming = true;
    let [asked, answered] = lead.clone();
    assert_eq!(footers(&[asked, run, answered, call, said]), expected);

    // What the subagent was allowed to do then is decided in the same turn.
    let mut decided = item("d-1", Kind::Approval);
    decided.meta.decision = "allow".into();
    (decided.created_at, decided.updated_at) = (answer("m-3", "", 30_000).created_at, answer("m-3", "", 30_000).updated_at);
    assert_eq!(footers(&[lead.to_vec(), vec![decided.clone()]].concat()), expected);
    // While a later turn runs, that decision is the last item: the later turn has no footer yet.
    let mut next = answer("m-4", "", 25_000);
    next.turn_id = "turn-2".into();
    let items = [lead.to_vec(), vec![next, decided]].concat();
    let rows = project(&items, &ProjectOptions { running: true, ..ProjectOptions::default() }).rows;
    let shown: Vec<_> = rows.into_iter().filter(|row| !row.footer.is_empty()).map(|row| (row.item_id, row.footer)).collect();
    assert_eq!(shown, expected);

    // A window that holds nothing else of the decision's turn: the running turn is still the newest.
    let mut before = answer("m-8", "", 20_000);
    before.turn_id = "turn-8".into();
    let mut running = answer("m-9", "", 25_000);
    running.turn_id = "turn-9".into();
    let mut decided = item("d-1", Kind::Approval);
    decided.meta.decision = "allow".into();
    let rows = project(&[before, running, decided], &ProjectOptions { running: true, ..ProjectOptions::default() }).rows;
    let shown: Vec<_> = rows.into_iter().filter(|row| !row.footer.is_empty()).map(|row| row.item_id).collect();
    assert_eq!(shown, ["m-8"]);

    for code in ["resume_leftover", "vendor_exit"] {
        let mut late = item("n-1", Kind::Notice);
        late.meta.code = code.into();
        (late.created_at, late.updated_at) = (answer("m-3", "", 44_000).created_at, answer("m-3", "", 44_000).updated_at);
        assert_eq!(footers(&[lead.to_vec(), vec![late]].concat()), expected, "{code}");
    }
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

/// A steered message the vendor has not taken stands where it was put or moved to, at a time that
/// says nothing of how long the turn worked (FUG-666).
#[test]
fn a_message_the_vendor_has_not_taken_does_not_time_the_turn() {
    let at = |millis| Some(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(millis));
    let mut asked = item("q-1", Kind::UserMessage);
    asked.view.text = "Count".into();
    asked.created_at = at(0);
    let lead = [asked, answer("m-1", "", 4_000)];
    let expected = vec![("m-1".to_owned(), "lead-model \u{b7} 4s".to_owned())];
    let steered = |status: &str, made, updated| {
        let mut more = item("q-2", Kind::UserMessage);
        more.view.text = "and more".into();
        more.meta.status = status.into();
        (more.created_at, more.updated_at) = (at(made), at(updated));
        more
    };
    // Waiting, sent while the answer was written and after it; then moved to the end much later.
    for more in [
        steered("awaiting_vendor", 2_000, 2_000),
        steered("awaiting_vendor", 30_000, 30_000),
        steered("not_delivered", 2_000, 7_200_000),
        steered("delivery_unknown", 2_000, 7_200_000),
    ] {
        let status = more.meta.status.clone();
        let [asked, answered] = lead.clone();
        assert_eq!(footers(&[asked.clone(), answered.clone(), more.clone()]), expected, "{status}, last");
        assert_eq!(footers(&[asked, more, answered]), expected, "{status}, before the answer");
    }
}

/// A compaction as an earlier version stored it: the row of its status was never closed.
fn left_compacting(turn: &str) -> RowItem {
    let mut row = item(&format!("{turn}-compacting"), Kind::Notice);
    row.turn_id = turn.into();
    row.meta.code = "status".into();
    row.view.text = "compacting".into();
    row
}

#[test]
fn a_compaction_that_was_never_closed_is_not_drawn_as_running() {
    let mut boundary = item("boundary", Kind::Notice);
    boundary.meta.code = "compacted".into();
    boundary.view.text = "Context compacted".into();
    let phase = |items: &[RowItem], running: bool| {
        let shown = project(items, &ProjectOptions { running, ..ProjectOptions::default() });
        let id = items[0].id.as_str();
        let drawn = shown.rows.iter().any(|row| row.item_id == id);
        drawn.then(|| shown.specs[id].detail.compacted.as_ref().map(|c| (c.phase, c.label.clone())).unwrap())
    };
    let old = left_compacting("turn-1");
    assert_eq!(phase(&[old.clone(), boundary], false), None, "its turn has the compacted row");
    let over = Some(("failed", "Compaction did not finish".to_owned()));
    assert_eq!(phase(std::slice::from_ref(&old), false), over);
    let mut used = item("usage", Kind::Usage);
    used.turn_id = "turn-1".into();
    assert_eq!(phase(&[old.clone(), used], true), over, "a turn with its usage is over");
    let mut next = item("next", Kind::UserMessage);
    next.turn_id = "turn-2".into();
    assert_eq!(phase(&[old.clone(), next], true), over, "a later turn");
    let running = Some(("running", "Compacting conversation\u{2026}".to_owned()));
    let live = phase(std::slice::from_ref(&old), true);
    assert_eq!(live.as_ref().map(|c| c.0), running.as_ref().map(|c| c.0));
    let mut vendors = old;
    vendors.turn_origin = "vendor".into();
    assert_eq!(phase(&[vendors], false).map(|c| c.0), Some("running"), "a turn of the vendor's own in a ready session");
}

#[test]
fn a_large_change_names_its_file_and_not_the_diff_line() {
    let [_, mut change] = edit("toolu_1", "/w/big.rs");
    change.view.title = "/w/big.rs".into();
    change.view.files = vec![FileSummary { header: "diff --git a//w/big.rs b//w/big.rs".into(), added: 2000, removed: 0 }];
    let rows = printed(&[change]);
    assert!(rows.contains("\"path\":\"/w/big.rs\"") && !rows.contains("diff --git a"), "{rows}");
}
