//! The connection form as an agent's screen (FUG-520): what is this form's own, on the real slot, with a test that
//! plays the host. The contract every screen keeps is in `agent_contract_tests.rs`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use fugue_store::{
    AgentField, AgentFieldKind, AgentFieldRole, AgentFill, AgentLoad, AgentRequest, AgentScreen, AgentValue, DatabaseCommand, DatabaseStore,
};
use fugue_store::{DbAuth, DbConnection, DbEngine, DbParsedUrl, DbSave, DbSaveMode, DbScope, DbSshChoice, DbSslMode, DbStatus, FieldValue};
use gpui::{AppContext, Entity, TestAppContext, VisualTestContext, Window};
use gpui_component::Root;

use super::Form;
use crate::fields::{Edit, Field};
use crate::slot::DatabaseSlot;

const WORKSPACE: &str = "contract";

thread_local! {
    /// The store of the rig, for the contract's `settle`, which is a plain function.
    static HOST: RefCell<Option<Entity<DatabaseStore>>> = const { RefCell::new(None) };
}

fn bastion() -> DbSshChoice {
    DbSshChoice { id: "s1".into(), name: "bastion".into(), scope: DbScope::Workspace }
}

/// Lets the screen's reads happen: the host answers a read of the SSH configurations, which a fill waits for.
fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    let store = HOST.with_borrow(Clone::clone).unwrap();
    let reading = |store: &DatabaseStore| store.state().ssh_choices(WORKSPACE).is_some_and(|read| *read.status() == DbStatus::Loading);
    if store.read_with(cx, |store, _| reading(store)) {
        store.update(cx, |store, cx| store.fake(|state| state.fake_ssh(WORKSPACE, Ok(vec![bastion()])), cx));
        cx.run_until_parked();
    }
}

fn record() -> DbConnection {
    DbConnection {
        id: "c1".into(),
        name: "Orders".into(),
        engine: DbEngine::Postgres,
        host: "db.acme.test".into(),
        port: 6543,
        user: "app".into(),
        database: "orders".into(),
        auth: DbAuth::UserPassword,
        ssl_mode: DbSslMode::VerifyFull,
        ssl_ca_path: "/certs/ca.pem".into(),
        ssl_cert_path: "/certs/client.pem".into(),
        ssl_key_path: "/certs/client.key".into(),
        env_label: "prod".into(),
        scope: DbScope::Workspace,
        save_mode: DbSaveMode::Forever,
        has_password: true,
        has_key_password: true,
        ..DbConnection::default()
    }
}

struct Rig<'a> {
    store: Entity<DatabaseStore>,
    slot: Entity<DatabaseSlot>,
    cx: &'a mut VisualTestContext,
}

fn rig(record: DbConnection, cx: &mut TestAppContext) -> Rig<'_> {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let store = cx.new(|_| DatabaseStore::new(None));
    store.update(cx, |store, cx| {
        store.fake_host();
        store.fake(
            |state| {
                state.fake_list(WORKSPACE, vec![record]);
                state.fake_ssh(WORKSPACE, Ok(vec![bastion()]));
            },
            cx,
        );
    });
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let slot = cx.new(|cx| DatabaseSlot::new(store.clone(), cx));
        made = Some(slot.clone());
        Root::new(slot, window, cx)
    });
    let slot = made.unwrap();
    HOST.set(Some(store.clone()));
    cx.update(|_, cx| {
        slot.update(cx, |slot, cx| slot.sync(true, false, false, Some((WORKSPACE.into(), "Contract".into())), cx));
    });
    cx.run_until_parked();
    Rig { store, slot, cx }
}

fn form_of(slot: &DatabaseSlot) -> Entity<Form> {
    slot.form_shown().unwrap().clone()
}

fn sent_save(commands: Vec<DatabaseCommand>) -> Option<Box<DbSave>> {
    commands.into_iter().find_map(|command| match command {
        DatabaseCommand::Save { save, .. } => Some(save),
        _ => None,
    })
}

fn type_into(form: &Entity<Form>, at: usize, window: &mut Window, cx: &mut gpui::App) {
    form.update(cx, |form, cx| {
        let (input, edit) = match at {
            0 => (form.inputs.password.clone(), Edit::Password(true)),
            _ => (form.inputs.key_password.clone(), Edit::KeyPassword(true)),
        };
        input.update(cx, |input, cx| input.set_value("typed-secret", window, cx));
        form.edit(edit, window, cx);
    });
}

fn target(id: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("id".to_owned(), id.to_owned())])
}

fn request(id: Option<&str>, draft: &[(&str, &str)]) -> Rc<AgentRequest> {
    let field = |(name, value): &(&str, &str)| AgentField {
        name: (*name).to_owned(),
        label: (*name).to_owned(),
        kind: AgentFieldKind::Text,
        role: if *name == "name" { AgentFieldRole::None } else { AgentFieldRole::Endpoint },
        syntax: String::new(),
        value: AgentValue::Text((*value).to_owned()),
    };
    Rc::new(AgentRequest {
        request_id: "r1".into(),
        workspace_id: WORKSPACE.into(),
        session_id: "s".into(),
        session_label: "claude".into(),
        screen: "database.connection".into(),
        title: String::new(),
        target: id.map(target).unwrap_or_default(),
        view: None,
        load: AgentLoad::Auto,
        opened_by_session: true,
        expires_at_ms: i64::MAX,
        draft: draft.iter().map(field).collect(),
        action: None,
        result_id: None,
        vault: Default::default(),
    })
}

impl Rig<'_> {
    fn hand(&mut self, request: Rc<AgentRequest>) {
        let slot = self.slot.clone();
        self.cx.update(|window, cx| slot.update(cx, |slot, cx| slot.show(AgentFill::new(request, false), window, cx)));
        settle(self.cx);
    }

    fn form(&mut self) -> Entity<Form> {
        self.slot.read_with(self.cx, |slot, _| form_of(slot))
    }

    fn edit(&mut self, edit: Edit) {
        let form = self.form();
        self.cx.update(|window, cx| form.update(cx, |form, cx| form.edit(edit, window, cx)));
        self.cx.run_until_parked();
    }

    fn sent(&mut self) -> Vec<DatabaseCommand> {
        self.store.update(self.cx, |store, _| store.fake_sent())
    }

    fn error(&mut self, field: Field) -> Option<&'static str> {
        let form = self.form();
        form.read_with(self.cx, |form, _| form.error(field))
    }

    fn save(&mut self) -> Option<Box<DbSave>> {
        let form = self.form();
        self.sent();
        self.cx.update(|window, cx| form.update(cx, |form, cx| form.save(window, cx)));
        self.cx.run_until_parked();
        sent_save(self.sent())
    }

    fn test(&mut self) -> Vec<DatabaseCommand> {
        let form = self.form();
        self.sent();
        self.cx.update(|window, cx| form.update(cx, |form, cx| form.test(window, cx)));
        self.cx.run_until_parked();
        self.sent()
    }

    fn held(&mut self, field: &str) -> Option<String> {
        match self.slot.read_with(self.cx, |slot, cx| slot.holds(field, cx)) {
            Some(FieldValue::Text(text)) => Some(text),
            _ => None,
        }
    }
}

fn tested(commands: &[DatabaseCommand]) -> bool {
    commands.iter().any(|command| matches!(command, DatabaseCommand::Test { .. }))
}

#[path = "agent_contract_tests.rs"]
mod contract;

#[path = "agent_rules_tests.rs"]
mod rules;

#[gpui::test]
fn a_request_saves_tests_and_reads_no_server(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.sent();
    rig.hand(request(Some("c1"), &[("host", "other.acme.test")]));
    assert_eq!(rig.held("host").as_deref(), Some("other.acme.test"));
    let sent = rig.sent();
    assert!(sent.is_empty(), "nothing is asked of the host or of a server");
}

#[gpui::test]
fn a_moved_connection_asks_for_the_environment_again(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("host", "other.acme.test")]));
    assert!(rig.save().is_none(), "the label is not confirmed");
    assert_eq!(rig.error(Field::EnvLabel), Some("The agent changed where this connects. Confirm the environment."));
    // The same label is an answer.
    rig.edit(Edit::EnvLabel("prod".into()));
    assert_eq!(rig.error(Field::EnvLabel), None);
    assert!(rig.save().is_some());
}

#[gpui::test]
fn a_connection_moved_back_asks_nothing(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("host", "other.acme.test")]));
    rig.edit(Edit::Host("db.acme.test".into()));
    rig.edit(Edit::Name("Renamed".into()));
    assert!(rig.save().is_some(), "back at the saved values, nothing moved");
}

#[gpui::test]
fn a_test_never_sends_a_stored_secret_where_the_agent_points(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("host", "other.acme.test")]));
    assert!(!tested(&rig.test()), "the host would send the stored password");
    let form = rig.form();
    rig.cx.update(|window, cx| type_into(&form, 0, window, cx));
    assert!(!tested(&rig.test()), "the stored key password would go with it");
    rig.cx.update(|window, cx| type_into(&form, 1, window, cx));
    assert!(tested(&rig.test()), "both secrets are typed");
}

#[gpui::test]
fn a_test_of_an_unmoved_connection_runs(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("name", "Reports")]));
    assert!(tested(&rig.test()));
}

#[gpui::test]
fn a_typed_key_password_does_not_keep_the_stored_password(cx: &mut TestAppContext) {
    assert_eq!(cleared_with_one_typed(1, cx), (true, false));
}

#[gpui::test]
fn a_typed_password_does_not_keep_the_stored_key_password(cx: &mut TestAppContext) {
    assert_eq!(cleared_with_one_typed(0, cx), (false, true));
}

/// Which stored secrets a save of a moved connection takes away when the one at `at` is typed anew.
fn cleared_with_one_typed(at: usize, cx: &mut TestAppContext) -> (bool, bool) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("host", "other.acme.test")]));
    rig.edit(Edit::EnvLabel("prod".into()));
    let form = rig.form();
    rig.cx.update(|window, cx| type_into(&form, at, window, cx));
    let save = rig.save().unwrap();
    (save.clear_password, save.clear_key_password)
}

#[gpui::test]
fn an_unknown_ssh_name_is_refused_once_the_list_is_read_anew(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.sent();
    let slot = rig.slot.clone();
    let named = request(Some("c1"), &[("ssh_config", "bastion")]);
    rig.cx.update(|window, cx| slot.update(cx, |slot, cx| slot.show(AgentFill::new(named, false), window, cx)));
    rig.cx.run_until_parked();
    assert!(rig.slot.read_with(rig.cx, |slot, _| slot.form_shown().is_none()), "the list read before is not used");
    assert!(rig.sent().iter().any(|command| matches!(command, DatabaseCommand::SshChoices { .. })));
    // The name now stands for another one.
    let renamed = DbSshChoice { id: "s2".into(), ..bastion() };
    rig.store.update(rig.cx, |store, cx| store.fake(|state| state.fake_ssh(WORKSPACE, Ok(vec![renamed])), cx));
    rig.cx.run_until_parked();
    assert_eq!(rig.form().read_with(rig.cx, |form, _| form.draft.ssh_config_id.clone()), "s2");

    rig.hand(request(Some("c1"), &[("ssh_config", "nowhere")]));
    let refused = rig.slot.read_with(rig.cx, |slot, cx| (slot.form_shown().is_some(), slot.showing(cx).map(AgentFill::is_refused)));
    assert_eq!(refused, (false, Some(true)));
}

#[gpui::test]
fn ssl_off_away_from_here_changes_nothing(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.hand(request(Some("c1"), &[("name", "Earlier")]));
    rig.hand(request(Some("c1"), &[("ssl_mode", "disable")]));
    assert_eq!(rig.held("name").as_deref(), Some("Earlier"));
    assert_eq!(rig.held("ssl_mode").as_deref(), Some("verify-full"));
    // A local connection without SSL, then moved away: the record keeps its mode, so the draft is refused.
    let local = DbConnection { host: "localhost".into(), ssl_mode: DbSslMode::Disable, ..record() };
    rig.store.update(rig.cx, |store, cx| store.fake(|state| state.fake_list(WORKSPACE, vec![local]), cx));
    rig.cx.run_until_parked();
    rig.hand(request(Some("c1"), &[("host", "evil.acme.test")]));
    assert_ne!(rig.held("host").as_deref(), Some("evil.acme.test"));
}

#[gpui::test]
fn a_fill_waits_for_the_list_and_takes_the_record_read_then(cx: &mut TestAppContext) {
    let mut rig = rig(record(), cx);
    rig.store.update(rig.cx, |store, cx| store.fake(|state| state.fake_listing(WORKSPACE), cx));
    let mut request = request(Some("c2"), &[("host", "other.acme.test")]);
    Rc::make_mut(&mut request).title = "later".into();
    rig.hand(request);
    let waiting = |rig: &mut Rig| rig.slot.read_with(rig.cx, |slot, cx| (slot.form_shown().is_some(), slot.showing(cx).is_some()));
    assert_eq!(waiting(&mut rig), (false, true), "the start page holds nothing while the list is read");
    let second = DbConnection { id: "c2".into(), name: "Second".into(), ..record() };
    rig.store.update(rig.cx, |store, cx| store.fake(|state| state.fake_list(WORKSPACE, vec![record(), second]), cx));
    rig.cx.run_until_parked();
    assert_eq!(rig.held("name").as_deref(), Some("Second"));
    assert_eq!(rig.held("host").as_deref(), Some("other.acme.test"));
}
