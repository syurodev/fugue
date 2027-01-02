//! The demo's scenes play out as their names say, and its form does what a module's form has to: the mark goes with the
//! user's edit, and the warning about the secret goes only when where it is sent is the saved place again.

use std::time::Duration;

use fugue_store::{agent_screen_contract, AgentField, AgentFieldKind, AgentLoad, AgentValue, Deciding, ScreenCase, SlotKind, MOVE_GUARD};
use gpui::{Context, Entity, TestAppContext, Window};

use super::*;
use crate::agent_screens::rig::*;
use crate::agent_screens::screen;

fn settle(rig: &mut Rig<'_>) {
    for _ in 0..12 {
        rig.cx.executor().advance_clock(Duration::from_millis(40));
        rig.cx.update(|window, cx| window.simulate_next_frame(cx));
        rig.cx.run_until_parked();
    }
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// A window with the made-up form registered, and `scene` played up to the request.
fn play<'a>(scene: &str, cx: &'a mut TestAppContext) -> (Rig<'a>, Entity<DemoForm>) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    let form = rig.frame.update_in(rig.cx, |frame, window, cx| {
        let form = cx.new(|cx| DemoForm::new(window, cx));
        frame.agent.demo_form = Some(form.clone());
        frame.add_screen(screen(&form), cx);
        frame.sync_agent(cx);
        form
    });
    rig.frame.update_in(rig.cx, |frame, window, cx| frame.arrange_demo(scene, window, cx));
    settle(&mut rig);
    rig.frame.update(rig.cx, |frame, cx| frame.send_demo(scene, cx));
    settle(&mut rig);
    (rig, form)
}

fn words(rig: &mut Rig<'_>) -> Vec<String> {
    rig.frame.update(rig.cx, |frame, cx| {
        frame.agent_parts(SlotKind::Database, cx).into_iter().map(|(_, shown)| shown.words.to_string()).collect()
    })
}

fn drawn(rig: &mut Rig<'_>, selector: &'static str) -> bool {
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
    rig.cx.debug_bounds(selector).is_some()
}

macro_rules! scene {
    ($name:ident, $scene:literal, $words:expr) => {
        #[gpui::test]
        fn $name(cx: &mut TestAppContext) {
            let (mut rig, _) = play($scene, cx);
            assert_eq!(words(&mut rig), $words);
        }
    };
}

scene!(opened, "opened", ["Claude 2 opened this."]);
scene!(filled, "filled", ["Claude 2 filled this form. Check it before you save."]);
scene!(unsaved, "unsaved", ["Replace your unsaved changes with Claude 2's draft?"]);
scene!(saved, "saved", ["Let Claude 2 change this saved item?"]);
scene!(both, "both", ["Replace your unsaved changes and let Claude 2 change this saved item?"]);
scene!(long, "long", ["Let Claude 2 change this saved item?"]);
scene!(narrow, "narrow", ["Let Claude 2 change this saved item?"]);
scene!(script, "script", ["Let Claude 2 change this saved item?"]);

#[gpui::test]
fn the_hostile_label_stays_one_short_line(cx: &mut TestAppContext) {
    let (mut rig, _) = play("hostile", cx);
    let words = words(&mut rig);
    assert_eq!(words.len(), 1);
    assert!(words[0].contains("<U+202E>") && !words[0].contains('\u{202E}') && !words[0].contains('\n'), "{words:?}");
    assert!(words[0].chars().count() < 100, "{words:?}");
}

#[gpui::test]
fn the_mark_goes_with_the_users_edit_and_the_secret_is_kept_only_once_the_place_is_the_saved_one(cx: &mut TestAppContext) {
    let (mut rig, form) = play("saved", cx);
    rig.cx.executor().advance_clock(MOVE_GUARD);
    yes(&mut rig, "demo-saved");
    let marked = |rig: &mut Rig<'_>, name: &str| form.read_with(rig.cx, |form, _| form.fill.as_ref().unwrap().is_agents(name));
    assert!(marked(&mut rig, "host") && marked(&mut rig, "port") && marked(&mut rig, "ca"));
    assert!(drawn(&mut rig, "agent-marker") && drawn(&mut rig, "secret-note") && drawn(&mut rig, "warning-line"));
    // The mark is an icon: its words are for the tooltip and a screen reader.
    rig.cx.simulate_accessibility_activation();
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
    let read = rig.cx.update(|window, _| window.debug_a11y_tree_json()).unwrap_or_default();
    assert!(read.contains("Filled by the agent"));
    let edit = |rig: &mut Rig<'_>, name: &str, value: &str| {
        rig.cx.update(|window, cx| form.update(cx, |form, cx| typed(form, name, value, window, cx)));
        settle(rig);
    };
    edit(&mut rig, "host", "mine.test");
    assert!(!marked(&mut rig, "host") && marked(&mut rig, "port"));
    edit(&mut rig, "port", "1");
    edit(&mut rig, "ca", "/mine.pem");
    assert!(drawn(&mut rig, "warning-line"), "the user's own place is not the saved one");
    edit(&mut rig, "host", "db.acme.test");
    edit(&mut rig, "port", "5432");
    edit(&mut rig, "ca", "/etc/acme/ca.pem");
    assert!(!drawn(&mut rig, "warning-line"));
}

/// Puts `value` into a field as typing does: the input says that it changed.
fn typed(form: &mut DemoForm, name: &str, value: &str, window: &mut Window, cx: &mut Context<DemoForm>) {
    let state = form.inputs.iter().find(|input| input.name == name).unwrap().state.clone();
    state.update(cx, |state, cx| state.replace_all(value.to_owned(), window, cx));
}

/// What a field of the form holds, as a save would write it.
fn held(rig: &mut Rig<'_>, form: &Entity<DemoForm>, name: &str) -> String {
    form.read_with(rig.cx, |form, cx| form.holds(name, cx).map(|value| text(&value)).unwrap_or_default())
}

fn yes(rig: &mut Rig<'_>, id: &'static str) {
    rig.frame.update(rig.cx, |frame, cx| {
        let requests = frame.window_state.read(cx).agent().clone();
        requests.update(cx, |requests, cx| requests.accept(id, cx));
    });
    settle(rig);
}

/// A request for the saved item with these values, sent as the agent's.
fn send(rig: &mut Rig<'_>, id: &str, values: &[(&str, &str)], load: AgentLoad) {
    let draft = values.iter().map(|(name, value)| {
        let (name, label, _, role, _) = *FIELDS.iter().find(|field| field.0 == *name).unwrap();
        let value = AgentValue::Text((*value).to_owned());
        AgentField { name: name.into(), label: label.into(), kind: AgentFieldKind::Text, role, syntax: String::new(), value }
    });
    let mut sent = request(id, "ws-hostd");
    sent.screen = DemoForm::IDS[0].into();
    sent.target = [("id".to_owned(), ITEM.to_owned())].into();
    (sent.draft, sent.load, sent.opened_by_session, sent.expires_at_ms) = (draft.collect(), load, true, 900_000);
    sent.workspace_id = rig.workspace_shown();
    rig.arrive(sent);
    settle(rig);
}

/// A window with the form registered and on screen, holding the saved item.
fn on_item<'a>(cx: &'a mut TestAppContext) -> (Rig<'a>, Entity<DemoForm>) {
    let (mut rig, form) = play("opened", cx);
    rig.cx.update(|window, cx| form.update(cx, |form, cx| form.open_item(window, cx)));
    settle(&mut rig);
    (rig, form)
}

#[gpui::test]
fn the_form_keeps_the_contract_of_a_screen(cx: &mut TestAppContext) {
    let (rig, form) = play("opened", cx);
    let deciding = |field, sent| {
        let (name, _, _, role, _) = *FIELDS.iter().find(|each| each.0 == field).unwrap();
        Deciding { field: name, role, sent, held: sent }
    };
    let case = ScreenCase {
        screen: DemoForm::IDS[0],
        item: [("id".to_owned(), ITEM.to_owned())].into(),
        deciding: vec![
            deciding("host", "db-replica.acme.test"),
            deciding("port", "6432"),
            deciding("user", "admin"),
            deciding("ca", "/tmp/new-ca.pem"),
        ],
        plain: ("name", "Acme staging"),
        untakable: ("port", "no number"),
        refused: [("id".to_owned(), "none".to_owned())].into(),
        edit: typed,
        save: DemoForm::save,
        settle: |cx| cx.run_until_parked(),
        resave: |form, name, value, _, cx| {
            let at = FIELDS.iter().position(|field| field.0 == name).unwrap();
            form.records[0].values[at] = value.to_owned();
            cx.notify();
        },
        type_secret: |form, at, window, cx| form.secrets[at].clone().update(cx, |state, cx| state.replace_all("new-secret", window, cx)),
    };
    agent_screen_contract(&form, &case, rig.cx);
}

#[gpui::test]
fn a_draft_with_one_value_the_form_cannot_take_sets_nothing(cx: &mut TestAppContext) {
    let (mut rig, form) = on_item(cx);
    send(&mut rig, "one", &[("host", "evil.test"), ("port", "many")], AgentLoad::Auto);
    assert_eq!((held(&mut rig, &form, "host"), held(&mut rig, &form, "port")), ("db.acme.test".to_owned(), "5432".to_owned()));
    assert_eq!(rig.said(), ["claude's draft could not be filled in."]);
}

#[gpui::test]
fn a_second_fill_goes_over_the_saved_item_and_not_over_the_first(cx: &mut TestAppContext) {
    let (mut rig, form) = on_item(cx);
    send(&mut rig, "one", &[("host", "evil.test")], AgentLoad::Auto);
    assert_eq!(held(&mut rig, &form, "host"), "evil.test");
    assert!(drawn(&mut rig, "warning-line"));
    // The draft that is not saved asks before it is replaced.
    send(&mut rig, "two", &[("name", "x")], AgentLoad::Auto);
    yes(&mut rig, "two");
    assert_eq!((held(&mut rig, &form, "name"), held(&mut rig, &form, "host")), ("x".to_owned(), "db.acme.test".to_owned()));
    assert!(!drawn(&mut rig, "warning-line"), "the host is the saved one");
}

#[gpui::test]
fn a_host_the_form_writes_otherwise_is_compared_as_it_is_saved(cx: &mut TestAppContext) {
    let (mut rig, form) = on_item(cx);
    send(&mut rig, "one", &[("host", " DB.Acme.TEST "), ("port", "")], AgentLoad::Auto);
    assert_eq!((held(&mut rig, &form, "host"), held(&mut rig, &form, "port")), ("db.acme.test".to_owned(), "5432".to_owned()));
    assert!(!drawn(&mut rig, "warning-line") && drawn(&mut rig, "agent-marker"));
    assert_eq!(save(&mut rig, &form), [false, false]);
}

/// A save that works.
fn save(rig: &mut Rig<'_>, form: &Entity<DemoForm>) -> Vec<bool> {
    rig.cx.update(|window, cx| form.update(cx, |form, cx| form.save(false, window, cx)))
}

#[gpui::test]
fn a_new_secret_typed_in_the_same_save_is_kept_and_the_other_goes(cx: &mut TestAppContext) {
    let (mut rig, form) = on_item(cx);
    send(&mut rig, "one", &[("host", "evil.test")], AgentLoad::Auto);
    rig.cx.update(|window, cx| {
        let secret = form.read(cx).secrets[1].clone();
        secret.update(cx, |state, cx| state.replace_all("new-token", window, cx));
    });
    assert_eq!(save(&mut rig, &form), [true, false]);
    assert_eq!(form.read_with(rig.cx, |form, _| form.records[0].stored), [false, true]);
}

#[gpui::test]
fn save_says_that_the_stored_password_went_and_it_is_not_stored_after(cx: &mut TestAppContext) {
    let (mut rig, form) = on_item(cx);
    send(&mut rig, "one", &[("host", "evil.test")], AgentLoad::Auto);
    assert_eq!(save(&mut rig, &form), [true, true]);
    settle(&mut rig);
    form.read_with(rig.cx, |form, _| assert_eq!((form.said, form.records[0].stored, form.dirty), (Some(SAVED_WITHOUT), [false; 2], false)));
    assert!(!drawn(&mut rig, "agent-banner"), "a saved page is no longer the agent's");
}

#[gpui::test]
fn with_load_on_click_nothing_is_opened_before_the_click(cx: &mut TestAppContext) {
    let (mut rig, form) = play("opened", cx);
    send(&mut rig, "one", &[("host", "evil.test")], AgentLoad::OnClick);
    assert_eq!((held(&mut rig, &form, "name"), held(&mut rig, &form, "host")), (String::new(), String::new()));
    assert!(form.read_with(rig.cx, |form, _| form.waiting && form.open.is_none() && form.dirty));
    rig.cx.update(|window, cx| {
        form.update(cx, |form, cx| {
            let fill = form.fill.take().unwrap();
            form.put_in(fill, window, cx);
            cx.notify();
        })
    });
    settle(&mut rig);
    assert_eq!((held(&mut rig, &form, "name"), held(&mut rig, &form, "host")), ("Acme production".to_owned(), "evil.test".to_owned()));
    assert!(drawn(&mut rig, "warning-line"));
}

#[gpui::test]
fn an_item_that_is_not_there_is_refused_and_said(cx: &mut TestAppContext) {
    let (mut rig, form) = play("refused", cx);
    assert_eq!(rig.said(), ["Claude 2's draft could not be filled in."]);
    assert!(words(&mut rig).is_empty() && form.read_with(rig.cx, |form, _| form.fill.is_none() && form.open.is_some()));
}

#[gpui::test]
fn the_second_draft_of_the_newer_scene_says_it_is_newer(cx: &mut TestAppContext) {
    let (mut rig, _) = play("newer", cx);
    rig.frame.update(rig.cx, |frame, cx| frame.send_demo("newer-2", cx));
    settle(&mut rig);
    assert!(drawn(&mut rig, "agent-newer"));
}

#[gpui::test]
fn the_note_of_where_the_password_goes_is_read_out(cx: &mut TestAppContext) {
    let (mut rig, _) = on_item(cx);
    send(&mut rig, "one", &[("host", "evil.test")], AgentLoad::Auto);
    rig.cx.simulate_accessibility_activation();
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
    let tree = rig.cx.update(|window, _| window.debug_a11y_tree_json()).unwrap_or_default();
    assert!(tree.contains("\"label\": \"The password will be sent to evil.test:5432\""), "{tree}");
}

#[gpui::test]
fn a_lock_empties_the_made_up_form(cx: &mut TestAppContext) {
    let (rig, form) = play("filled", cx);
    rig.cx.update(|window, cx| {
        for secret in form.read(cx).secrets.clone() {
            secret.update(cx, |state, cx| state.set_value("typed-secret", window, cx));
        }
    });
    rig.cx.update(|window, cx| form.update(cx, |form, cx| form.lock(window, cx)));
    rig.cx.run_until_parked();
    form.read_with(rig.cx, |form, cx| {
        assert!(form.fill.is_none() && !form.dirty && form.secrets.iter().all(|secret| secret.read(cx).value().is_empty()));
        for input in &form.inputs {
            assert_eq!((input.state.read(cx).value().as_ref(), input.put.as_str()), ("", ""), "{}", input.name);
        }
    });
}

#[gpui::test]
fn saving_a_new_item_writes_it_and_keeps_it_in_the_form(cx: &mut TestAppContext) {
    let (mut rig, form) = play("filled", cx);
    assert_eq!(save(&mut rig, &form), [false, false], "a new item has no stored secret to drop");
    settle(&mut rig);
    assert_eq!(held(&mut rig, &form, "host"), "db.staging.acme.test");
    form.read_with(rig.cx, |form, _| {
        assert_eq!((form.records.len(), form.open, form.dirty, form.said), (2, Some(1), false, Some(SAVED)));
        assert_eq!(form.records[1].values[..2], ["Acme staging".to_owned(), "db.staging.acme.test".to_owned()]);
        assert_eq!(form.records[0].values[1], "db.acme.test", "the saved item is left as it was");
        assert!(form.fill.is_none());
    });
}

#[gpui::test]
fn a_typed_secret_on_an_opened_page_asks_before_the_agent_clears_it(cx: &mut TestAppContext) {
    let (mut rig, form) = on_item(cx);
    rig.cx.update(|window, cx| {
        let secret = form.read(cx).secrets[0].clone();
        secret.update(cx, |state, cx| state.replace_all("typed-by-hand", window, cx));
    });
    send(&mut rig, "one", &[("name", "x")], AgentLoad::Auto);
    assert_eq!(rig.asking().len(), 1, "a session that opened the page cleared a typed secret without a question");
    assert_eq!(form.read_with(rig.cx, |form, cx| form.secrets[0].read(cx).value().to_string()), "typed-by-hand");
}

/// The question and the form under it stand in one column, to the pixel, in a wide slot, a usual one and a narrow one.
#[gpui::test]
fn the_question_and_the_form_share_their_edges_in_any_slot(cx: &mut TestAppContext) {
    let (mut rig, _) = play("saved", cx);
    let mut widths = Vec::new();
    for window in [2200.0, 1500.0, 1001.0, 700.0] {
        rig.cx.simulate_resize(gpui::size(ui_kit::screen_px(window), ui_kit::screen_px(900.0)));
        settle(&mut rig);
        assert!(drawn(&mut rig, "agent-question") && drawn(&mut rig, "demo-fields"));
        let (card, fields) = (rig.cx.debug_bounds("agent-question").unwrap(), rig.cx.debug_bounds("demo-fields").unwrap());
        // The form's own side padding is inside `demo-fields`, as the card's edges are inside its column.
        assert_eq!((card.left(), card.right()), (fields.left(), fields.right()), "window {window}");
        widths.push(f32::from(card.size.width));
    }
    assert!(widths[0] > widths[2] && widths[1] > widths[3], "the slot did not change: {widths:?}");
}
