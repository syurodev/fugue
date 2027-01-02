//! The rules of a filled form that a later change of the user, the record or the vault puts to work (FUG-520).

use gpui_component::WindowExt as _;

use super::*;
use crate::fields::Tab;

fn parsed(host: &str, password: bool) -> Box<DbParsedUrl> {
    Box::new(DbParsedUrl {
        engine: DbEngine::Postgres,
        host: host.into(),
        port: 5432,
        database: "orders".into(),
        user: "app".into(),
        ssl_mode: DbSslMode::Default,
        ssl_ca_path: String::new(),
        ssl_cert_path: String::new(),
        ssl_key_path: String::new(),
        password_present: password,
        pending_id: if password { "pending".into() } else { String::new() },
    })
}

const OPEN_HERE: [(&str, &str); 2] = [("host", "localhost"), ("ssl_mode", "disable")];

/// The mode the form holds, and whether it is marked as the fill's.
fn ssl(rig: &mut Rig) -> (Option<String>, bool) {
    let mode = rig.held("ssl_mode");
    let marked = rig.form().read_with(rig.cx, |form, _| form.marked(Field::SslMode));
    (mode, marked)
}

fn off() -> Option<String> {
    Some("disable".into())
}

fn on() -> Option<String> {
    Some("require".into())
}

#[gpui::test]
fn ssl_off_of_an_agent_does_not_follow_a_pasted_url_elsewhere(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(None, &OPEN_HERE));
    rig.edit(Edit::Url(parsed("db.acme.test", true)));
    assert_eq!(ssl(&mut rig), (on(), true));
    let held = rig.form().read_with(rig.cx, |form, _| (form.draft.held.is_some(), form.draft.held_lost));
    assert_eq!(held, (true, false), "the URL's password goes with the mode its server starts with");
    // From then on it follows the place, as a default does.
    rig.edit(Edit::Host("127.0.0.1".into()));
    assert_eq!(rig.held("ssl_mode"), off());
}

#[gpui::test]
fn ssl_off_of_an_agent_ends_with_another_host_or_a_tunnel(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(None, &OPEN_HERE));
    rig.edit(Edit::Host("127.0.0.1".into()));
    assert_eq!(ssl(&mut rig), (off(), true), "still on this machine");
    rig.edit(Edit::Host("db.acme.test".into()));
    assert_eq!(ssl(&mut rig), (on(), true));

    rig.hand(request(None, &OPEN_HERE));
    rig.edit(Edit::SshConfig("s1".into()));
    assert_eq!(rig.held("ssl_mode"), on(), "a tunnel ends at another machine");
    rig.edit(Edit::SshConfig(String::new()));
    assert_eq!(rig.held("ssl_mode"), off());
}

#[gpui::test]
fn a_saved_remote_pointed_here_with_ssl_off_and_corrected_is_encrypted_again(cx: &mut TestAppContext) {
    let remote = DbConnection { ssl_ca_path: String::new(), ssl_cert_path: String::new(), ssl_key_path: String::new(), ..record() };
    let remote = DbConnection { has_key_password: false, ssl_mode: DbSslMode::Require, ..remote };
    let mut rig = rig(remote, cx);
    rig.hand(request(Some("c1"), &OPEN_HERE));
    assert_eq!(rig.held("ssl_mode"), off());
    rig.edit(Edit::Host("db.acme.test".into()));
    assert_eq!(ssl(&mut rig), (on(), true));
}

#[gpui::test]
fn ssl_off_of_an_agent_does_not_end_weaker_than_the_saved_mode(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    let saved = Some("verify-full".to_owned());
    rig.hand(request(Some("c1"), &OPEN_HERE));
    assert_eq!(rig.held("ssl_mode"), off());
    rig.edit(Edit::Host("db.acme.test".into()));
    assert_eq!(ssl(&mut rig), (saved.clone(), true));
    rig.edit(Edit::Host("localhost".into()));
    assert_eq!(rig.held("ssl_mode"), saved, "a saved connection's mode does not follow the host");
}

#[gpui::test]
fn the_box_to_remove_a_stored_secret_stays_away_while_the_place_is_moved(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    let moved = |rig: &mut Rig| rig.form().read_with(rig.cx, |form, _| form.agent.moved);
    rig.hand(request(Some("c1"), &[("host", "other.acme.test")]));
    let form = rig.form();
    rig.cx.update(|window, cx| type_into(&form, 0, window, cx));
    rig.cx.update(|window, cx| type_into(&form, 1, window, cx));
    assert_eq!(moved(&mut rig), (true, true), "typed or not");
    rig.edit(Edit::Host("db.acme.test".into()));
    assert_eq!(moved(&mut rig), (false, false));
}

#[gpui::test]
fn ssl_off_the_user_chose_stays_theirs(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(None, &OPEN_HERE));
    rig.edit(Edit::SslMode(DbSslMode::Disable));
    rig.edit(Edit::Host("db.acme.test".into()));
    assert_eq!(rig.held("ssl_mode"), off());
    // The password of a URL is not held for SSL the host would refuse it over.
    rig.edit(Edit::Url(parsed("other.acme.test", true)));
    let held = rig.form().read_with(rig.cx, |form, _| (form.draft.held.is_some(), form.draft.held_lost));
    assert_eq!((rig.held("ssl_mode"), held), (off(), (false, true)));
}

#[gpui::test]
fn a_new_connection_asks_for_no_confirmation_and_drops_nothing(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(None, &[("host", "other.acme.test"), ("user", "app"), ("database", "orders"), ("name", "New")]));
    assert!(rig.save().is_none(), "no label is chosen yet");
    assert_ne!(rig.error(Field::EnvLabel), Some(CONFIRM));
    rig.edit(Edit::EnvLabel("dev".into()));
    let save = rig.save().unwrap();
    assert_eq!((save.clear_password, save.clear_key_password), (false, false));
}

const CONFIRM: &str = "The agent changed where this connects. Confirm the environment.";

/// A saved connection whose password the host may hold without its record saying so.
fn handed_over(save_mode: DbSaveMode) -> DbConnection {
    DbConnection { save_mode, has_password: false, has_key_password: false, ..record() }
}

fn a_handed_over_password_is_not_tested(save_mode: DbSaveMode, cx: &mut TestAppContext) {
    let mut rig = rig(handed_over(save_mode), cx);
    rig.hand(request(Some("c1"), &[("host", "other.acme.test")]));
    assert!(!tested(&rig.test()), "the host would send the password handed over for {save_mode:?}");
    let form = rig.form();
    rig.cx.update(|window, cx| type_into(&form, 0, window, cx));
    assert!(!tested(&rig.test()), "the key password too");
    rig.cx.update(|window, cx| type_into(&form, 1, window, cx));
    assert!(tested(&rig.test()));
}

#[gpui::test]
fn a_test_with_a_never_kept_password_is_held_back(cx: &mut TestAppContext) {
    a_handed_over_password_is_not_tested(DbSaveMode::Never, cx);
}

#[gpui::test]
fn a_test_with_a_password_kept_until_restart_is_held_back(cx: &mut TestAppContext) {
    a_handed_over_password_is_not_tested(DbSaveMode::UntilRestart, cx);
}

#[gpui::test]
fn the_secret_note_and_the_tab_mark_follow_the_fill(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    let shown = |rig: &mut Rig| {
        rig.form().read_with(rig.cx, |form, cx| {
            (form.secret_place(cx), [Tab::General, Tab::Security, Tab::Advanced].map(|tab| form.marked_tab(tab)))
        })
    };
    rig.hand(request(Some("c1"), &[]));
    assert_eq!(shown(&mut rig), (Some("db.acme.test:6543".into()), [false; 3]), "a form that was only opened");
    rig.hand(request(Some("c1"), &[("host", "other.acme.test"), ("ssh_config", "bastion")]));
    let place = "other.acme.test:6543 through the SSH configuration bastion";
    assert_eq!(shown(&mut rig), (Some(place.into()), [true, true, false]));
    rig.edit(Edit::Host("db.acme.test".into()));
    rig.edit(Edit::SshConfig(String::new()));
    assert_eq!(shown(&mut rig).1, [false; 3], "the marks go with the user's edits");
}

#[gpui::test]
fn a_list_of_ssh_configurations_that_cannot_be_read_refuses_the_fill(cx: &mut TestAppContext) {
    let rig = rig(record(), cx);
    let slot = rig.slot.clone();
    let named = request(Some("c1"), &[("ssh_config", "bastion")]);
    rig.cx.update(|window, cx| slot.update(cx, |slot, cx| slot.show(AgentFill::new(named, false), window, cx)));
    rig.cx.run_until_parked();
    rig.store.update(rig.cx, |store, cx| store.fake(|state| state.fake_ssh(WORKSPACE, Err("unavailable")), cx));
    rig.cx.run_until_parked();
    let refused = rig.slot.read_with(rig.cx, |slot, cx| (slot.form_shown().is_some(), slot.showing(cx).map(AgentFill::is_refused)));
    assert_eq!(refused, (false, Some(true)));
}

impl Rig<'_> {
    fn lock(&mut self) {
        let slot = self.slot.clone();
        self.cx.update(|window, cx| slot.update(cx, |slot, cx| slot.lock(window, cx)));
        self.cx.run_until_parked();
    }

    /// The comment of the form, while one is shown.
    fn comment(&mut self) -> Option<String> {
        self.slot.read_with(self.cx, |slot, cx| slot.form_shown().map(|form| form.read(cx).draft.comment.clone()))
    }

    fn shows_a_fill(&mut self) -> bool {
        self.slot.read_with(self.cx, |slot, cx| slot.showing(cx).is_some())
    }

    fn holds_unsaved(&mut self) -> bool {
        let probe = request(Some("c1"), &[]);
        self.slot.read_with(self.cx, |slot, cx| slot.holds_unsaved(&probe, cx))
    }
}

#[gpui::test]
fn a_lock_keeps_what_the_user_changed_in_a_form_an_agent_only_opened(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[]));
    rig.edit(Edit::Comment("mine".into()));
    rig.lock();
    assert_eq!(rig.comment().as_deref(), Some("mine"));
    assert!(!rig.shows_a_fill(), "nothing of the request stays with it");
}

#[gpui::test]
fn a_lock_keeps_what_the_user_changed_after_a_save_that_worked(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("name", "Reports")]));
    let saved = rig.save().unwrap().connection.clone();
    let store = rig.store.clone();
    store.update(rig.cx, |store, cx| {
        assert!(store.fake_written(Ok(Some(saved.clone())), cx));
        store.fake(|state| state.fake_list(WORKSPACE, vec![saved]), cx);
    });
    rig.cx.run_until_parked();
    rig.edit(Edit::Comment("mine".into()));
    rig.lock();
    assert_eq!(rig.comment().as_deref(), Some("mine"));
    assert!(!rig.shows_a_fill(), "nothing of the request stays with it");
}

#[gpui::test]
fn a_lock_empties_a_form_that_holds_a_value_of_an_agent(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("name", "Reports")]));
    rig.edit(Edit::Comment("mine".into()));
    rig.lock();
    assert_eq!(rig.comment(), None);
}

#[gpui::test]
fn an_open_delete_question_is_work_and_its_yes_says_when_the_form_is_gone(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[]));
    assert!(!rig.holds_unsaved());
    let form = rig.form();
    rig.cx.update(|window, cx| form.update(cx, |form, cx| form.ask_delete(window, cx)));
    rig.cx.run_until_parked();
    assert!(rig.holds_unsaved());
    rig.cx.update(|window, cx| window.close_all_dialogs(cx));
    rig.cx.run_until_parked();
    assert!(!rig.holds_unsaved(), "a question that was closed");

    // Asked again, and the form is replaced under the question.
    rig.cx.update(|window, cx| form.update(cx, |form, cx| form.ask_delete(window, cx)));
    rig.cx.run_until_parked();
    drop(form);
    let slot = rig.slot.clone();
    rig.cx.update(|window, cx| slot.update(cx, |slot, cx| slot.new_connection(window, cx)));
    rig.cx.run_until_parked();
    rig.sent();
    let Some(yes) = rig.cx.debug_bounds("dialog-action") else { panic!("the question is not drawn") };
    rig.cx.simulate_click(yes.center(), gpui::Modifiers::none());
    rig.cx.run_until_parked();
    assert!(rig.sent().is_empty(), "nothing is deleted");
    assert!(rig.cx.update(|window, cx| window.has_active_dialog(cx)), "the question stays to say why");
}
