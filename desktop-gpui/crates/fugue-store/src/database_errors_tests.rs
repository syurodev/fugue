//! Which sentence a failed step of a test gets.

use fugue_hostlink::{DbStep, DbStepStatus, DbTestStep};

use super::*;

fn failed(error_code: &str, tunnel_error_code: &str) -> &'static str {
    database_step_failure(&DbTestStep {
        step: DbStep::Tunnel,
        status: DbStepStatus::Failed,
        error_code: error_code.to_owned(),
        tunnel_error_code: tunnel_error_code.to_owned(),
    })
}

#[test]
fn every_code_of_the_tunnel_has_its_own_sentence() {
    let database = failed("database.tunnel_failed", "");
    let generic = failed("something.new", "");
    assert_ne!(database, generic);
    let codes = [
        "ssh.not_found",
        "ssh.invalid_config",
        "ssh.host_key_unknown",
        "ssh.host_key_changed",
        "ssh.host_key_revoked",
        "ssh.key_file_not_found",
        "ssh.key_file_invalid",
        "ssh.passphrase_required",
        "ssh.password_required",
        "ssh.auth_failed",
        "ssh.connect_failed",
        "ssh.forward_limit",
    ];
    for code in codes {
        let sentence = failed("database.tunnel_failed", code);
        assert!(sentence != database && sentence != generic, "{code}: {sentence}");
    }
}

#[test]
fn a_tunnel_code_without_a_sentence_leaves_the_database_code_to_speak() {
    let said = failed("database.tunnel_failed", "ssh.something_new");
    assert_eq!(said, failed("database.tunnel_failed", ""));
    assert_ne!(said, failed("something.new", ""), "not the sentence for an unknown code");
}

#[test]
fn only_the_ssh_service_and_the_vault_speak_for_the_tunnel() {
    let database = failed("database.tunnel_failed", "");
    for general in ["unavailable", "invalid_argument", "canceled"] {
        assert_eq!(failed("database.tunnel_failed", general), database, "{general}");
    }
    assert_ne!(failed("database.tunnel_failed", "failed_precondition"), database);
}
