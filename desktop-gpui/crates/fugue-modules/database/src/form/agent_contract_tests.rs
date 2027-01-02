//! The contract of an agent's screen (FUG-520), run on the real slot: how the user's edits, saves, reads and typed
//! secrets are made on this form.

use fugue_store::{agent_screen_contract, Deciding, ScreenCase};

use super::*;

/// The edit the user's typing or picking makes.
fn edit_of(field: &str, value: &str) -> Edit {
    let text = value.to_owned();
    let engine = if value == "mysql" { DbEngine::MySql } else { DbEngine::Postgres };
    let mode = match value {
        "disable" => DbSslMode::Disable,
        "require" => DbSslMode::Require,
        "verify-ca" => DbSslMode::VerifyCa,
        _ => DbSslMode::VerifyFull,
    };
    match field {
        "name" => Edit::Name(text),
        "engine" => Edit::Engine(engine),
        "host" => Edit::Host(text),
        "port" => Edit::Port(text),
        "user" => Edit::User(text),
        "database" => Edit::Database(text),
        "ssh_config" => Edit::SshConfig(if value.is_empty() { text } else { "s1".into() }),
        "ssl_mode" => Edit::SslMode(mode),
        "ca_path" => Edit::CaPath(text),
        "cert_path" => Edit::CertPath(text),
        "key_path" => Edit::KeyPath(text),
        _ => panic!("no edit of `{field}`"),
    }
}

fn edit(slot: &mut DatabaseSlot, field: &str, value: &str, window: &mut Window, cx: &mut gpui::Context<DatabaseSlot>) {
    form_of(slot).update(cx, |form, cx| form.edit(edit_of(field, value), window, cx));
}

/// The user confirms the environment, as the form asks for a moved connection, and presses Save.
fn press_save(form: &Entity<Form>, window: &mut Window, cx: &mut gpui::App) -> Option<Box<DbSave>> {
    form.update(cx, |form, cx| {
        let label = form.draft.env_label.clone();
        form.edit(Edit::EnvLabel(label), window, cx);
        let store = form.store.clone();
        store.update(cx, |store, _| store.fake_sent());
        form.save(window, cx);
        sent_save(store.update(cx, |store, _| store.fake_sent()))
    })
}

fn save(slot: &mut DatabaseSlot, fails: bool, window: &mut Window, cx: &mut gpui::Context<DatabaseSlot>) -> Vec<bool> {
    let form = form_of(slot);
    let Some(save) = press_save(&form, window, cx) else { return vec![false, false] };
    let store = form.read(cx).store.clone();
    let answer = if fails { Err("unavailable") } else { Ok(Some(save.connection.clone())) };
    let kept = store.read(cx).state().detailed(WORKSPACE, "c1").unwrap().clone();
    let listed = if fails { kept } else { save.connection.clone() };
    // The host answers the write, and then the list that is read again after one.
    store.update(cx, |store, cx| {
        assert!(store.fake_written(answer, cx));
        store.fake(|state| state.fake_list(WORKSPACE, vec![listed]), cx);
    });
    vec![save.clear_password, save.clear_key_password]
}

fn resave(slot: &mut DatabaseSlot, field: &str, value: &str, _: &mut Window, cx: &mut gpui::Context<DatabaseSlot>) {
    let store = form_of(slot).read(cx).store.clone();
    let mut record = store.read(cx).state().detailed(WORKSPACE, "c1").unwrap().clone();
    match edit_of(field, value) {
        Edit::Name(text) => record.name = text,
        Edit::Engine(engine) => record.engine = engine,
        Edit::Host(text) => record.host = text,
        Edit::Port(text) => record.port = text.parse().unwrap(),
        Edit::User(text) => record.user = text,
        Edit::Database(text) => record.database = text,
        Edit::SshConfig(id) => record.ssh_config_id = id,
        Edit::SslMode(mode) => record.ssl_mode = mode,
        Edit::CaPath(text) => record.ssl_ca_path = text,
        Edit::CertPath(text) => record.ssl_cert_path = text,
        Edit::KeyPath(text) => record.ssl_key_path = text,
        _ => unreachable!(),
    }
    store.update(cx, |store, cx| store.fake(|state| state.fake_list(WORKSPACE, vec![record]), cx));
}

fn type_secret(slot: &mut DatabaseSlot, at: usize, window: &mut Window, cx: &mut gpui::Context<DatabaseSlot>) {
    type_into(&form_of(slot), at, window, cx);
}

fn decides(field: &'static str, role: AgentFieldRole, value: &'static str) -> Deciding {
    Deciding { field, role, sent: value, held: value }
}

#[gpui::test]
fn the_form_keeps_the_contract_of_an_agents_screen(cx: &mut TestAppContext) {
    let rig = rig(record(), cx);
    let (endpoint, anchor) = (AgentFieldRole::Endpoint, AgentFieldRole::TrustAnchor);
    let case = ScreenCase {
        screen: "database.connection",
        item: target("c1"),
        deciding: vec![
            decides("host", endpoint, "other.acme.test"),
            decides("engine", endpoint, "mysql"),
            decides("port", endpoint, "7000"),
            decides("database", endpoint, "billing"),
            decides("user", endpoint, "admin"),
            decides("ssh_config", endpoint, "bastion"),
            decides("ssl_mode", endpoint, "require"),
            decides("ca_path", anchor, "/certs/other-ca.pem"),
            decides("cert_path", anchor, "/certs/other.pem"),
            decides("key_path", anchor, "/certs/other.key"),
        ],
        plain: ("name", "Reports"),
        untakable: ("port", "99999"),
        refused: target("missing"),
        edit,
        save,
        settle,
        resave,
        type_secret,
    };
    agent_screen_contract(&rig.slot, &case, rig.cx);
}
