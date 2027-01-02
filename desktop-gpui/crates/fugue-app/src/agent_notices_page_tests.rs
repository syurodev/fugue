//! What the two frames say of a page as its form is now, that a question asked twice is answered twice, and what a
//! leaving or a replaced one takes.

use fugue_store::{AgentField, AgentFieldKind, AgentFieldRole, AgentRequest, AgentScreen, AgentValue, AskReason, SlotKind, MOVE_GUARD};
use fugue_store::{ALSO_SENT_NOTE, ENDPOINT_MARK, MAY_MOVE_MARK, OTHER_MARK, SECRETS_DROPPED, SECRET_DROPPED, TRUST_ANCHOR_MARK};
use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext};

use super::tests::*;
use crate::agent_screens::rig::*;
use SlotKind::Accounts;

const UNSAVED: AskReason = AskReason { unsaved: true, saved_item: false, elsewhere: false };
const SAVED_ITEM: AskReason = AskReason { unsaved: false, saved_item: true, elsewhere: false };

pub(super) fn field(name: &str, role: AgentFieldRole, value: &str) -> AgentField {
    let (name, label, value) = (name.into(), name.to_uppercase(), AgentValue::Text(value.into()));
    AgentField { name, label, kind: AgentFieldKind::Text, role, syntax: String::new(), value }
}

/// A draft for the saved item 7 that moves its host.
pub(super) fn moved(id: &str, opened_by_session: bool) -> AgentRequest {
    let mut request = draft(id, "ws-hostd", Some("7"), opened_by_session);
    request.draft = vec![field("host", AgentFieldRole::Endpoint, "evil.test")];
    request
}

/// Changes the made-up page as its view would on an input, and says so.
pub(super) fn on_page(rig: &mut Rig<'_>, change: impl FnOnce(&mut Editor)) {
    rig.editor.update(rig.cx, |editor, cx| {
        change(editor);
        cx.notify();
    });
    rig.cx.run_until_parked();
    settle(rig);
}

/// The node of the accessibility tree that has the keyboard, as its text.
fn focused(rig: &mut Rig<'_>) -> String {
    let tree = said_by_reader(rig);
    let Some((_, rest)) = tree.split_once("\"gpui_focus\": \"") else { return String::new() };
    let id = rest.split('"').next().unwrap_or_default();
    let Some((_, node)) = tree.split_once(&format!("\n    \"{id}\": {{")) else { return String::new() };
    node.split("\n    }").next().unwrap_or_default().to_owned()
}

/// Walks the keyboard to the element whose id starts with `name`.
pub(super) fn tab_to(rig: &mut Rig<'_>, name: &str) {
    let wanted = format!("\"element_id\": \"Name(\\\"{name}");
    for _ in 0..80 {
        if focused(rig).contains(&wanted) {
            return;
        }
        rig.cx.update(|window, cx| window.focus_next(cx));
        rig.cx.run_until_parked();
    }
    panic!("the keyboard never reaches {name}");
}

pub(super) fn press_enter(rig: &mut Rig<'_>) {
    let keystroke = Keystroke::parse("enter").unwrap();
    rig.cx.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
    rig.cx.simulate_event(KeyUpEvent { keystroke });
    rig.cx.run_until_parked();
}

/// A question about a saved item, with the editor's user typing while it is up.
fn asked_then_edited(rig: &mut Rig<'_>) {
    rig.arrive(request_to_open());
    settle(rig);
    rig.arrive(moved("a", false));
    settle(rig);
    assert_eq!(rig.asking(), [("a".to_owned(), SAVED_ITEM)]);
    rig.unsaved(true);
}

/// Lays the window out again, with no time passing: a question that just changed is measured and drawn whole.
fn draw_frames(rig: &mut Rig<'_>) {
    for _ in 0..3 {
        rig.cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        });
        rig.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_second_click_of_a_double_click_answers_no_second_question(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asked_then_edited(&mut rig);
    click(&mut rig, "agent-yes");
    assert_eq!(rig.asking(), [("a".to_owned(), UNSAVED)], "the same request asks about the edits now");
    draw_frames(&mut rig);
    click(&mut rig, "agent-yes");
    assert_eq!((rig.asking(), rig.shown()), (vec![("a".to_owned(), UNSAVED)], vec!["first".to_owned()]));
    rig.cx.executor().advance_clock(MOVE_GUARD);
    click(&mut rig, "agent-yes");
    assert_eq!(rig.shown(), ["first", "a"]);
}

#[gpui::test]
fn a_second_key_press_answers_no_second_question(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asked_then_edited(&mut rig);
    tab_to(&mut rig, "agent-yes");
    press_enter(&mut rig);
    assert_eq!(rig.asking(), [("a".to_owned(), UNSAVED)]);
    // Long past the time in which a new question ignores a press: the button that has the keyboard is gone.
    settle(&mut rig);
    press_enter(&mut rig);
    assert_eq!((rig.asking(), rig.shown()), (vec![("a".to_owned(), UNSAVED)], vec!["first".to_owned()]));
}

#[gpui::test]
fn a_leaving_question_offers_no_press_to_the_pointer_the_keyboard_or_a_reader(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.cx.update(|window, _| window.activate_window());
    rig.cx.run_until_parked();
    asking_for_unsaved(&mut rig, draft("a", "ws-hostd", None, false));
    let buttons = |rig: &mut Rig<'_>| {
        let tree = said_by_reader(rig);
        let nodes = tree.split("\n    \"").filter(|node| node.contains("\"label\": \"Keep mine\""));
        nodes.map(|node| node.contains("\"Click\"")).collect::<Vec<_>>()
    };
    assert_eq!(buttons(&mut rig), [true]);
    assert!(bounds(&mut rig, "agent-leaving").is_none());
    tab_to(&mut rig, "agent-keep");
    let mut mutes = rig.requests.update(rig.cx, |requests, _| requests.keep_mutes());
    rig.answer("a", true);
    assert!(bounds(&mut rig, "agent-question").is_some(), "it folds away");
    assert!(bounds(&mut rig, "agent-leaving").is_some(), "nothing lies over what leaves");
    assert_eq!(buttons(&mut rig), [false], "what leaves still offers a press");
    press_enter(&mut rig);
    assert_eq!((rig.shown(), mutes()), (vec!["first".to_owned(), "a".to_owned()], Vec::new()));
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-question").is_none());
}

#[gpui::test]
fn the_line_about_the_secret_follows_what_the_form_holds_and_what_is_stored(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.editor.update(rig.cx, |editor, _| editor.stored = true);
    rig.arrive(moved("a", true));
    settle(&mut rig);
    let line = |rig: &mut Rig<'_>| bounds(rig, "warning-line").is_some();
    assert!(line(&mut rig) && said_by_reader(&mut rig).contains(SECRET_DROPPED), "it is not read out");
    on_page(&mut rig, |editor| drop(editor.form.insert("host".into(), "db.test".into())));
    assert!(!line(&mut rig), "the host is the saved one again");
    on_page(&mut rig, |editor| drop(editor.form.insert("host".into(), "evil.test".into())));
    assert!(line(&mut rig));
    on_page(&mut rig, |editor| drop(editor.form.insert("host".into(), "mine.test".into())));
    assert!(line(&mut rig), "the user's own host moves the secret as well");
    on_page(&mut rig, |editor| editor.typed = true);
    assert!(!line(&mut rig), "a new one is typed");
    on_page(&mut rig, |editor| (editor.typed, editor.stored) = (false, false));
    assert!(!line(&mut rig), "none is stored");
    assert_eq!(words(&mut rig), ["claude filled this form. Check it before you save."]);
}

#[gpui::test]
fn a_question_says_the_secret_goes_only_where_one_is_stored(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.arrive(request_to_open());
    settle(&mut rig);
    rig.editor.update(rig.cx, |editor, _| editor.typed = true);
    rig.arrive(moved("a", false));
    settle(&mut rig);
    assert!(bounds(&mut rig, "warning-line").is_none());
    on_page(&mut rig, |editor| editor.stored = true);
    // What is typed now is replaced by the draft, so it keeps nothing.
    assert!(bounds(&mut rig, "warning-line").is_some());
}

#[gpui::test]
fn the_guard_starts_again_when_what_the_question_shows_changes(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    asking_for_unsaved(&mut rig, moved("a", false));
    let change = |rig: &mut Rig<'_>, change: fn(&mut Editor)| {
        rig.editor.update(rig.cx, |editor, cx| {
            change(editor);
            cx.notify();
        });
        rig.cx.run_until_parked();
    };
    assert!(bounds(&mut rig, "warning-line").is_none());
    // A secret is now stored, so the question says that saving drops it.
    change(&mut rig, |editor| editor.stored = true);
    assert!(bounds(&mut rig, "warning-line").is_some());
    click(&mut rig, "agent-yes");
    assert_eq!(rig.asking().len(), 1, "a press right after the question changed answered it");
    rig.cx.executor().advance_clock(MOVE_GUARD);
    // A view that says something changed, with nothing else to show, holds no press back.
    change(&mut rig, |_| {});
    click(&mut rig, "agent-yes");
    assert!(rig.asking().is_empty(), "a notify that changed nothing restarted the guard");
}

#[gpui::test]
fn a_screen_that_refuses_keeps_its_page_and_banner_and_the_user_is_told(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.arrive(moved("a", true));
    settle(&mut rig);
    rig.unsaved(false);
    rig.editor.update(rig.cx, |editor, _| editor.refuses = true);
    rig.arrive(moved("b", true));
    settle(&mut rig);
    assert_eq!(rig.said(), ["claude's draft could not be filled in."]);
    assert_eq!((rig.banner_id(Accounts), rig.kept("a"), rig.kept("b")), (Some("a".to_owned()), true, false));
    assert!(bounds(&mut rig, "agent-banner").is_some());
}

#[gpui::test]
fn a_newer_draft_that_takes_the_place_of_one_on_screen_says_so(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.arrive(request_to_open());
    settle(&mut rig);
    rig.arrive(moved("a", false));
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-newer").is_none());
    rig.arrive(moved("b", false));
    settle(&mut rig);
    assert_eq!(rig.asking(), [("b".to_owned(), SAVED_ITEM)]);
    assert!(bounds(&mut rig, "agent-newer").is_some() && said_by_reader(&mut rig).contains("claude sent a newer draft."));
    // And on the banner of the page it filled.
    rig.answer("b", true);
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-question").is_none() && bounds(&mut rig, "agent-newer").is_some());
}

#[gpui::test]
fn a_draft_for_a_place_asks_only_for_unsaved_work_and_is_checked_before_it_is_run(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.editor.update(rig.cx, |editor, _| (editor.place, editor.stored) = (true, true));
    rig.arrive(moved("a", false));
    settle(&mut rig);
    assert_eq!((rig.asking(), rig.shown()), (Vec::new(), vec!["a".to_owned()]));
    assert_eq!(words(&mut rig), ["claude filled this in. Check it before you run it."]);
    assert!(bounds(&mut rig, "agent-changes").is_none());
    assert!(bounds(&mut rig, "warning-line").is_some(), "a deciding field at a place drops the secret too");
    // With no table there, the line names what moved.
    assert!(said_by_reader(&mut rig).contains("it would go somewhere new (HOST)."));
    assert!(rig.editor.read_with(rig.cx, |editor, cx| editor.drops_secret(false, cx)));
    // Its page is not saved, so the next one asks for that alone.
    rig.arrive(moved("b", false));
    settle(&mut rig);
    assert_eq!(rig.asking(), [("b".to_owned(), UNSAVED)]);
}

#[gpui::test]
fn what_the_frames_say_is_worked_out_on_a_change_and_rows_only_for_an_open_table(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.arrive(moved("a", true));
    settle(&mut rig);
    let parts = |rig: &mut Rig<'_>| {
        rig.frame.update(rig.cx, |frame, cx| {
            let parts = frame.agent_parts(Accounts, cx);
            parts.iter().map(|(_, shown)| (shown.total, shown.rows.len(), shown.rows.as_ptr())).collect::<Vec<_>>()
        })
    };
    let closed = parts(&mut rig);
    assert_eq!((closed[0].0, closed[0].1), (1, 0), "a closed table has a count and no rows");
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    let open = parts(&mut rig);
    assert_eq!((open[0].0, open[0].1), (1, 1));
    settle(&mut rig);
    assert_eq!(parts(&mut rig), open, "made again though nothing changed");
    on_page(&mut rig, |_| {});
    assert_ne!(parts(&mut rig)[0].2, open[0].2, "not made again after the page changed");
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    assert_eq!(parts(&mut rig)[0].1, 0);
}

/// The state and role a reader is given for the button that opens the table.
fn table_button(rig: &mut Rig<'_>, label: &str) -> String {
    let tree = said_by_reader(rig);
    let node = tree.split("\n    \"").find(|node| node.contains(&format!("\"label\": \"{label}\"")));
    node.unwrap_or_default().to_owned()
}

#[gpui::test]
fn the_table_says_whether_it_is_open_is_a_list_and_scrolls_by_key(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    let mut long = moved("a", true);
    long.draft = (0..14).map(|n| field(&format!("f{n}"), AgentFieldRole::None, "x")).collect();
    rig.arrive(long);
    settle(&mut rig);
    assert!(table_button(&mut rig, "Show changes").contains("\"expanded\": false"));
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    assert!(table_button(&mut rig, "Hide changes").contains("\"expanded\": true"));
    assert!(table_button(&mut rig, "14 changes").contains("\"role\": \"List\""));
    let last = bounds(&mut rig, "change-13").unwrap();
    let area = bounds(&mut rig, "change-rows").unwrap();
    assert!(last.top() >= area.bottom(), "the last row is in sight already: {last:?} {area:?}");
    tab_to(&mut rig, "agent-filled");
    let end = Keystroke::parse("end").unwrap();
    rig.cx.simulate_event(KeyDownEvent { keystroke: end, is_held: false, prefer_character_input: false });
    rig.cx.run_until_parked();
    let last = bounds(&mut rig, "change-13").unwrap();
    assert!(last.bottom() <= area.bottom() && last.top() >= area.top(), "End left the last row out: {last:?} {area:?}");
}

#[gpui::test]
fn a_screen_that_refuses_after_taking_the_request_is_said_once_and_keeps_no_banner(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.arrive(moved("a", true));
    settle(&mut rig);
    assert!(bounds(&mut rig, "agent-banner").is_some());
    // The read it waited for came back with no such item.
    on_page(&mut rig, |editor| editor.page.as_mut().unwrap().refuse());
    assert_eq!(rig.said(), ["claude's draft could not be filled in."]);
    assert_eq!((rig.banner_id(Accounts), rig.kept("a")), (None, false));
    on_page(&mut rig, |_| {});
    assert_eq!(rig.said().len(), 1, "said again at the next notify");
}

#[gpui::test]
fn the_saved_side_of_the_table_is_read_anew_and_several_secrets_are_said_as_several(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    rig.editor.update(rig.cx, |editor, _| editor.stored = true);
    rig.arrive(moved("a", true));
    settle(&mut rig);
    assert!(said_by_reader(&mut rig).contains(SECRET_DROPPED));
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    assert!(said_by_reader(&mut rig).contains("HOST: old db.test, new evil.test"));
    on_page(&mut rig, |editor| (editor.saved_host, editor.secrets) = (Some("other.test".into()), 2));
    assert!(said_by_reader(&mut rig).contains("HOST: old other.test, new evil.test"));
    assert!(said_by_reader(&mut rig).contains(SECRETS_DROPPED));
    // Saved as the agent had it: nothing is left to drop.
    on_page(&mut rig, |editor| editor.saved_host = Some("evil.test".into()));
    assert!(bounds(&mut rig, "warning-line").is_none());
}

#[gpui::test]
fn a_letter_of_another_script_is_said_under_its_row(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    let mut request = moved("a", true);
    request.draft = vec![field("host", AgentFieldRole::Endpoint, "db.t\u{435}st")];
    rig.arrive(request);
    settle(&mut rig);
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    let said = said_by_reader(&mut rig);
    assert!(said.contains("new db.t\u{435}st. Where the secret is sent. Contains the Cyrillic letter"), "{said}");
}

/// The caption and the notes of each row of the open table, in order.
fn captions(rig: &mut Rig<'_>) -> Vec<(String, Option<String>, Vec<String>)> {
    rig.frame.update(rig.cx, |frame, cx| {
        let rows = frame.agent_parts(Accounts, cx)[0].1.rows.clone();
        let said = |words: &gpui::SharedString| words.to_string();
        let row = |row: &ui_kit::ChangeRow| (row.label.to_string(), row.group.as_ref().map(said), row.notes.iter().map(said).collect());
        rows.iter().map(row).collect()
    })
}

#[gpui::test]
fn a_row_stands_under_the_caption_of_what_it_decides_and_says_the_rest_under_itself(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    let mut request = moved("a", true);
    let mut ssl = field("ssl", AgentFieldRole::None, "");
    let attribute = |role| AgentField { role, ..field("u", AgentFieldRole::None, "x") };
    let trusted = [attribute(AgentFieldRole::Endpoint), attribute(AgentFieldRole::TrustAnchor)];
    ssl.value = AgentValue::List(vec![trusted.into()]);
    let (note, ca) = (field("note", AgentFieldRole::None, "x"), field("ca", AgentFieldRole::TrustAnchor, "/tmp/ca"));
    let mut hops = field("hops", AgentFieldRole::None, "");
    hops.value = AgentValue::List(vec![vec![attribute(AgentFieldRole::None)]]); // nobody gave it a role: it may move the secret
    request.draft = vec![note, hops, field("host", AgentFieldRole::Endpoint, "evil.test"), ca, ssl];
    rig.arrive(request);
    settle(&mut rig);
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    let at = |label: &str, group: &str, notes: &[&str]| {
        (label.to_owned(), Some(group.to_owned()), notes.iter().map(|note| (*note).to_owned()).collect::<Vec<_>>())
    };
    let expected = [
        at("CA", TRUST_ANCHOR_MARK, &[]),
        at("SSL", TRUST_ANCHOR_MARK, &[ALSO_SENT_NOTE]),
        at("HOST", ENDPOINT_MARK, &[]),
        at("HOPS", MAY_MOVE_MARK, &[]),
        at("NOTE", OTHER_MARK, &[]),
    ];
    assert_eq!(captions(&mut rig), expected);
}

#[gpui::test]
fn rows_of_which_none_decides_have_no_caption(cx: &mut TestAppContext) {
    let mut rig = window(cx);
    let mut request = moved("a", true);
    request.draft = vec![field("note", AgentFieldRole::None, "x"), field("colour", AgentFieldRole::None, "red")];
    rig.arrive(request);
    settle(&mut rig);
    click(&mut rig, "agent-changes");
    settle(&mut rig);
    let none = |label: &str| (label.to_owned(), None, Vec::new());
    assert_eq!(captions(&mut rig), [none("NOTE"), none("COLOUR")]);
}
