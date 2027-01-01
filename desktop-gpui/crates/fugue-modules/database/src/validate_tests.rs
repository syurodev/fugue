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

#[test]
fn a_secret_over_the_hosts_limit_is_an_error_at_its_field() {
    let draft = with([Edit::KeyPath("/etc/client.key".into()), Edit::CertPath("/etc/client.pem".into())]);
    assert!(secret_errors(&draft, 4096, 4096).is_empty());
    let both = secret_errors(&draft, 4097, 4097);
    assert!(error_of(&both, Field::Password).is_some() && error_of(&both, Field::KeyPassword).is_some());
    // A secret that is not sent is not looked at.
    assert!(secret_errors(&with([Edit::SignIn(DbAuth::NoAuth)]), 4097, 4097).is_empty());
    assert!(error_of(&secret_errors(&valid(), 1, 4097), Field::KeyPassword).is_none());
}

#[test]
fn an_error_of_a_test_alone_is_said_also_after_a_save() {
    let removing = with([Edit::ClearPassword(true)]);
    let (found, stopping) = (errors(&removing, &[]), test_errors(&removing, &[]));
    assert!(said(&found, &stopping, Field::Password, true, true).is_some());
    assert_eq!(said(&found, &stopping, Field::Password, false, true), None);
    let found = errors(&Draft::new("ws"), &[]);
    assert!(said(&found, &Errors::new(), Field::Host, false, true).is_some());
    assert_eq!(said(&found, &Errors::new(), Field::Host, false, false), None);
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
    // The host wants a user with no sign-in too.
    assert!(wrong(&with([Edit::SignIn(DbAuth::NoAuth), Edit::User(String::new())]), Field::User));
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
    assert_eq!(test_errors(&draft, &[]), Errors::new());
}

#[test]
fn a_test_stops_for_what_the_host_would_refuse_of_a_name_a_label_a_comment_or_a_filter() {
    let stops = |edit: Edit, field: Field| error_of(&test_errors(&with([edit]), &[]), field).is_some();
    assert!(stops(Edit::Name("a\u{202e}b".into()), Field::Name));
    assert!(stops(Edit::EnvLabel("perf lab".into()), Field::EnvLabel));
    assert!(stops(Edit::Comment("x".repeat(1001)), Field::Comment));
    assert!(stops(Edit::Schemas(vec!["a".into(); MAX_FILTER_ENTRIES + 1]), Field::Schemas));
    // The shape of a sensitive column is the form's rule: the host takes it.
    assert!(!stops(Edit::Sensitive("users.email".into()), Field::Sensitive));
    assert!(stops(Edit::Sensitive("x".repeat(513)), Field::Sensitive));
}

#[test]
fn a_test_with_the_stored_password_to_be_removed_asks_for_one() {
    let removing = with([Edit::ClearPassword(true)]);
    assert_eq!(error_of(&test_errors(&removing, &[]), Field::Password), Some(PASSWORD_TO_TEST));
    assert_eq!(error_of(&errors(&removing, &[]), Field::Password), None, "a save may remove it");
    let typed = with([Edit::ClearPassword(true), Edit::Password(true)]);
    assert_eq!(error_of(&test_errors(&typed, &[]), Field::Password), None);
}

#[test]
fn a_comment_is_counted_in_characters_and_keeps_line_breaks() {
    assert!(!wrong(&with([Edit::Comment("\u{e9}".repeat(1000))]), Field::Comment));
    assert!(wrong(&with([Edit::Comment("\u{e9}".repeat(1001))]), Field::Comment));
    assert!(!wrong(&with([Edit::Comment("one\r\ntwo\n\tthree".into())]), Field::Comment));
    assert!(wrong(&with([Edit::Comment("a\u{200b}b".into())]), Field::Comment));
}

#[test]
fn a_label_uses_the_hosts_alphabet_after_lower_casing() {
    assert!(!wrong(&with([Edit::EnvLabel(" Perf_2.Lab-A ".into())]), Field::EnvLabel));
    for label in ["perf lab", "d\u{e9}v", "a/b"] {
        assert!(wrong(&with([Edit::EnvLabel(label.into())]), Field::EnvLabel), "{label}");
    }
}

#[test]
fn a_host_uses_the_hosts_characters() {
    for host in ["db.example.internal", "db_1", "::1", "fe80::1", "10.0.0.1"] {
        assert!(!wrong(&with([Edit::Host(host.into())]), Field::Host), "{host}");
    }
    for host in ["-db", "d b", "[::1]", "db.example.internal:5432", "d\u{e9}", "a%b"] {
        assert!(wrong(&with([Edit::Host(host.into())]), Field::Host), "{host}");
    }
    assert!(wrong(&with([Edit::Host("a".repeat(254))]), Field::Host));
}

#[test]
fn a_certificate_path_is_absolute_or_under_home_while_ssl_is_on() {
    for path in ["/etc/ssl/ca.pem", "~/certs/ca.pem"] {
        assert!(!wrong(&with([Edit::CaPath(path.into())]), Field::CaPath), "{path}");
    }
    for path in ["ca.pem", "~ca.pem", "./ca.pem", "/tmp/a\nb"] {
        assert!(wrong(&with([Edit::CaPath(path.into())]), Field::CaPath), "{path:?}");
    }
    // With SSL off the host keeps no path, so none is wrong.
    assert!(!wrong(&with([Edit::CaPath("ca.pem".into()), Edit::SslMode(DbSslMode::Disable)]), Field::CaPath));
}

#[test]
fn a_user_and_a_database_are_at_most_128_bytes_with_nothing_hidden() {
    assert!(!wrong(&with([Edit::User("u".repeat(128)), Edit::Database("d".repeat(128))]), Field::User));
    assert!(wrong(&with([Edit::User("u".repeat(129))]), Field::User));
    assert!(wrong(&with([Edit::Database("\u{e9}".repeat(65))]), Field::Database));
    assert!(wrong(&with([Edit::User("a\u{feff}".into())]), Field::User));
    assert!(wrong(&with([Edit::Database("a\u{7}".into())]), Field::Database));
}

#[test]
fn a_name_has_nothing_hidden_and_a_schema_entry_is_bounded() {
    assert!(wrong(&with([Edit::Name("Or\u{ad}ders".into())]), Field::Name));
    assert!(!wrong(&with([Edit::Name("Orders \u{1F600}".into())]), Field::Name));
    assert!(wrong(&with([Edit::Schemas(vec!["s".repeat(513)])]), Field::Schemas));
}

#[test]
fn too_many_schema_names_are_said_at_once() {
    let over = with([Edit::Schemas(vec!["a".into(); MAX_FILTER_ENTRIES + 1])]);
    assert!(said_at_once(&over, Field::Schemas));
    assert!(!said_at_once(&with([Edit::Schemas(vec!["a".into(); MAX_FILTER_ENTRIES])]), Field::Schemas));
    assert!(!said_at_once(&over, Field::Host));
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
