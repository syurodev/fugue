use fugue_store::{DbAuth, DbScope, DbSshChoice, DbSslMode};

use super::*;
use crate::fields::Edit;
use crate::sending::port_of;

fn valid() -> Draft {
    let mut draft = Draft::new("ws-1");
    for edit in
        [Edit::Name("Orders".into()), Edit::Host("db.example.internal".into()), Edit::User("app".into()), Edit::EnvLabel("dev".into())]
    {
        draft.apply(edit);
    }
    draft
}

fn with(edits: impl IntoIterator<Item = Edit>) -> Draft {
    let mut draft = valid();
    for edit in edits {
        draft.apply(edit);
    }
    draft
}

fn wrong(draft: &Draft, field: Field) -> bool {
    error_of(&errors(draft, &[]), field).is_some()
}

#[test]
fn a_complete_draft_has_no_error() {
    assert_eq!(errors(&valid(), &[]), Errors::new());
}

#[test]
fn name_host_port_user_and_label_are_required() {
    let mut draft = Draft::new("");
    draft.apply(Edit::Port("70000".into()));
    for field in [Field::Name, Field::Host, Field::Port, Field::User, Field::EnvLabel] {
        assert!(wrong(&draft, field), "{field:?}");
    }
    assert!(wrong(&with([Edit::Host("user@host/db".into())]), Field::Host));
    assert!(!wrong(&with([Edit::SignIn(DbAuth::NoAuth), Edit::User(String::new())]), Field::User));
}

#[test]
fn a_port_is_1_to_65535_in_digits() {
    assert_eq!(port_of("5432"), Some(5432));
    assert_eq!(port_of(" 65535 "), Some(65535));
    for bad in ["", "0", "65536", "54a", "-1", "+1", "5432.0"] {
        assert_eq!(port_of(bad), None, "{bad}");
    }
}

#[test]
fn a_custom_label_is_bounded_and_has_nothing_hidden() {
    assert!(!wrong(&with([Edit::EnvLabel("Perf-Lab".into())]), Field::EnvLabel));
    for label in ["   ".to_owned(), "x".repeat(33), "pr\u{202e}od".to_owned()] {
        assert!(wrong(&with([Edit::EnvLabel(label.clone())]), Field::EnvLabel), "{label:?}");
    }
}

#[test]
fn a_global_connection_may_name_only_a_global_ssh_configuration() {
    let choices = [DbSshChoice { id: "ssh-ws".into(), name: "Bastion".into(), scope: DbScope::Workspace }];
    let global = with([Edit::Scope(DbScope::Global), Edit::SshConfig("ssh-ws".into())]);
    assert!(error_of(&errors(&global, &choices), Field::SshConfig).is_some());
    let local = with([Edit::Scope(DbScope::Workspace), Edit::SshConfig("ssh-ws".into())]);
    assert!(error_of(&errors(&local, &choices), Field::SshConfig).is_none());
}

#[test]
fn a_certificate_and_its_key_come_together_and_a_pattern_has_three_parts() {
    assert!(wrong(&with([Edit::KeyPath("/k.pem".into())]), Field::CertPath));
    assert!(wrong(&with([Edit::CertPath("/c.pem".into())]), Field::KeyPath));
    assert!(wrong(&with([Edit::Sensitive("public.users.email\nusers.email".into())]), Field::Sensitive));
    assert!(wrong(&with([Edit::Sensitive("public..email".into())]), Field::Sensitive));
    assert!(!wrong(&with([Edit::Sensitive("public.users.*".into())]), Field::Sensitive));
    assert!(wrong(&with([Edit::Schemas(vec!["a".into(); MAX_FILTER_ENTRIES + 1])]), Field::Schemas));
}

#[test]
fn a_test_needs_no_name_and_no_label() {
    let mut draft = Draft::new("");
    draft.apply(Edit::Host("db.example.internal".into()));
    draft.apply(Edit::User("app".into()));
    let stopping: Errors = errors(&draft, &[]).into_iter().filter(|(field, _)| stops_test(*field)).collect();
    assert_eq!(stopping, Errors::new());
    assert!(stops_test(Field::Host) && stops_test(Field::KeyPath));
}

#[test]
fn it_warns_of_an_open_tunnel_and_of_no_encryption_away_from_this_machine() {
    assert!(warnings(&valid()).is_empty());
    let open = with([Edit::SignIn(DbAuth::NoAuth), Edit::SshConfig("ssh-1".into())]);
    assert_eq!(warnings(&open).len(), 1);
    assert!(warnings(&with([Edit::SignIn(DbAuth::NoAuth)])).is_empty());
    assert_eq!(warnings(&with([Edit::SslMode(DbSslMode::Disable)])).len(), 1);
    let local = with([Edit::Host("localhost".into()), Edit::SslMode(DbSslMode::Disable)]);
    assert!(warnings(&local).is_empty());
}
