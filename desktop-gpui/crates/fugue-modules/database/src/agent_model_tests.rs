//! What the form takes of an agent's draft, without a window.

use fugue_store::{AgentFieldKind, DbAuth, DbConnection, DbSslMode};

use super::*;

fn drafted(fields: &[(&str, &str)]) -> Vec<AgentField> {
    let field = |(name, value): &(&str, &str)| AgentField {
        name: (*name).to_owned(),
        label: (*name).to_owned(),
        kind: AgentFieldKind::Text,
        role: AgentFieldRole::Endpoint,
        syntax: String::new(),
        value: AgentValue::Text((*value).to_owned()),
    };
    fields.iter().map(field).collect()
}

fn saved(host: &str, ssl_mode: DbSslMode) -> Draft {
    Draft::of(&DbConnection {
        id: "c1".into(),
        name: "Orders".into(),
        engine: DbEngine::Postgres,
        host: host.into(),
        port: 5432,
        user: "app".into(),
        auth: DbAuth::UserPassword,
        ssl_mode,
        env_label: "dev".into(),
        ..DbConnection::default()
    })
}

fn new() -> Draft {
    Draft::new("ws")
}

fn choice(id: &str, name: &str, scope: DbScope) -> DbSshChoice {
    DbSshChoice { id: id.into(), name: name.into(), scope }
}

fn takes(base: &Draft, fields: &[(&str, &str)], ssh: &[DbSshChoice]) -> Option<Draft> {
    fill_over(base, &drafted(fields), Some(ssh)).map(|made| made.draft)
}

#[test]
fn ssl_is_off_only_for_this_machine_without_a_tunnel() {
    let local = takes(&new(), &[("host", "localhost"), ("ssl_mode", "disable")], &[]).unwrap();
    assert!(local.ssl_mode == DbSslMode::Disable);
    // A new form follows the host when the draft names no mode.
    let away = takes(&new(), &[("host", "db.acme.test")], &[]).unwrap();
    assert!(away.ssl_mode == DbSslMode::Require);
    for host in ["db.acme.test", "127.0.0.2", "localhost.acme.test"] {
        assert!(takes(&new(), &[("host", host), ("ssl_mode", "disable")], &[]).is_none(), "{host}");
    }
    // The record keeps its mode: a host moved away from this machine would go unencrypted.
    let record = saved("localhost", DbSslMode::Disable);
    assert!(takes(&record, &[("host", "db.acme.test")], &[]).is_none());
    assert!(takes(&record, &[("host", "db.acme.test"), ("ssl_mode", "require")], &[]).is_some());
    // The same for a record that changed after the host's check: the draft asked for no encryption where it is now away.
    assert!(takes(&saved("db.acme.test", DbSslMode::Require), &[("ssl_mode", "disable")], &[]).is_none());
    // A choice the user saved stays theirs when the draft says nothing of where it goes.
    assert!(takes(&saved("db.acme.test", DbSslMode::Disable), &[("port", "6432")], &[]).is_some());
    let tunnel = [choice("s1", "bastion", DbScope::Global)];
    let through = takes(&new(), &[("host", "localhost"), ("ssh_config", "bastion"), ("ssl_mode", "disable")], &tunnel);
    assert!(through.is_none(), "a tunnel ends at another machine");
}

#[test]
fn an_ssh_configuration_is_named_by_exactly_one_listed_one() {
    let one = [choice("s1", "caf\u{e9}", DbScope::Global)];
    // The same name, typed as two code points.
    let made = takes(&new(), &[("ssh_config", "cafe\u{301}")], &one).unwrap();
    assert_eq!(made.ssh_config_id, "s1");
    assert!(takes(&new(), &[("ssh_config", "other")], &one).is_none());
    assert!(takes(&new(), &[("ssh_config", "")], &one).is_none());
    let two = [choice("s1", "bastion", DbScope::Global), choice("s2", "bastion", DbScope::Workspace)];
    assert!(takes(&new(), &[("ssh_config", "bastion")], &two).is_none());
    assert_eq!(ssh_name(&two, "s1"), "bastion (global)");
    assert_eq!(ssh_name(&two, "s2"), "bastion (workspace)");
    assert_eq!(ssh_name(&one, "gone"), "gone");
    // A name that reads like the label of another, and two of one name and scope, are still told apart.
    let alike = [two[0].clone(), two[1].clone(), choice("s3", "bastion (global)", DbScope::Global)];
    assert_eq!(ssh_name(&alike, "s1"), "bastion (global, s1)");
    assert_eq!((ssh_name(&alike, "s2"), ssh_name(&alike, "s3")), ("bastion (workspace)".into(), "bastion (global)".into()));
    let same = [two[0].clone(), choice("s4", "bastion", DbScope::Global)];
    assert_ne!(ssh_name(&same, "s1"), ssh_name(&same, "s4"));
    // A global connection takes no configuration of a workspace.
    let mut global = new();
    global.scope = DbScope::Global;
    assert!(takes(&global, &[("ssh_config", "bastion")], &two[1..]).is_none());
    assert!(fill_over(&new(), &drafted(&[("ssh_config", "bastion")]), None).is_none(), "not read yet");
}

#[test]
fn one_value_the_form_cannot_take_refuses_them_all() {
    let untakable: [&[(&str, &str)]; 11] = [
        &[("colour", "#ff0000")],
        &[("env_label", "prod")],
        &[("password", "x")],
        &[("engine", "sqlite")],
        &[("port", "99999")],
        &[("ssl_mode", "off")],
        &[("host", "-x")],
        &[("name", "two\nlines")],
        &[("host", "localhost"), ("host", "db.acme.test")],
        // With SSL off a save keeps no file.
        &[("host", "localhost"), ("ssl_mode", "disable"), ("ca_path", "/certs/ca.pem")],
        &[("cert_path", "/certs/client.pem")],
    ];
    for fields in untakable {
        assert!(takes(&new(), &[&[("name", "ok")], fields].concat(), &[]).is_none(), "{:?}", fields);
    }
    let list = vec![AgentField { value: AgentValue::List(Vec::new()), ..drafted(&[("name", "")]).remove(0) }];
    assert!(fill_over(&new(), &list, Some(&[])).is_none());
}

#[test]
fn what_the_form_moves_with_a_value_is_named_and_the_values_are_as_saved() {
    let made = fill_over(&new(), &drafted(&[("engine", "mysql"), ("host", " localhost "), ("comment", "a\r\nb")]), Some(&[])).unwrap();
    assert_eq!(value_of(&made.draft, Some(&[]), Field::Host).unwrap(), "localhost");
    assert_eq!(value_of(&made.draft, Some(&[]), Field::Comment).unwrap(), "a\nb");
    let derived: Vec<(&str, &str)> = made.derived.iter().map(|derived| (derived.field.name(), derived.value.as_str())).collect();
    assert_eq!(derived, [("port", "3306"), ("ssl_mode", "disable")]);
    let port = fill_over(&new(), &drafted(&[("port", "05433")]), Some(&[])).unwrap();
    assert_eq!(value_of(&port.draft, None, Field::Port).unwrap(), "5433");
    assert!(port.derived.is_empty());
}
