//! `SshConfigService` over the socket: who may call it, what leaves the host and what the `ssh`
//! topic says.

use fugue_proto::generated::fugue::ssh::v1 as pb;
use fugue_rpc::CallError;
use futures::FutureExt;
use russh::keys::ssh_key::LineEnding;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt as _;

use super::*;
use crate::services::ssh::tests::server::{ed25519, Fake, Options};

const SECRET: &str = "canary-ssh-passphrase";

macro_rules! ssh_calls {
    ($($method:ident($request:ty) -> $response:ty = $name:literal;)+) => {
        impl Client {
            $(async fn $method(&self, request: $request) -> Result<$response, CallError> {
                self.0.unary(concat!("/fugue.ssh.v1.SshConfigService/", $name), request, Some(DEADLINE)).await
            })+
        }
    };
}

ssh_calls! {
    ssh_list(pb::ListRequest) -> pb::ListResponse = "List";
    ssh_get(pb::GetRequest) -> pb::GetResponse = "Get";
    ssh_save(pb::SaveRequest) -> pb::SaveResponse = "Save";
    ssh_delete(pb::DeleteRequest) -> pb::DeleteResponse = "Delete";
    ssh_duplicate(pb::DuplicateRequest) -> pb::DuplicateResponse = "Duplicate";
    ssh_provide(pb::ProvideSecretRequest) -> pb::ProvideSecretResponse = "ProvideSecret";
    ssh_trust(pb::TrustHostKeyRequest) -> pb::TrustHostKeyResponse = "TrustHostKey";
}

fn config(name: &str, save_mode: pb::SshSaveMode) -> pb::SshConfig {
    pb::SshConfig {
        name: name.to_owned(),
        host: "host.test".to_owned(),
        user: "deploy".to_owned(),
        auth: pb::SshAuth::SSH_AUTH_PASSWORD.into(),
        save_mode: save_mode.into(),
        scope_kind: pb::SshScopeKind::SSH_SCOPE_KIND_GLOBAL.into(),
        ..Default::default()
    }
}

async fn save(client: &Client, config: pb::SshConfig, secret: &str) -> Result<pb::SshConfig, CallError> {
    let mut request = pb::SaveRequest { secret: secret.as_bytes().to_vec(), ..Default::default() };
    *request.config.get_or_insert_default() = config;
    let answer = client.ssh_save(request).await?;
    Ok(answer.config.into_option().unwrap())
}

#[tokio::test]
async fn the_app_manages_configurations_and_no_secret_leaves_the_host() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let mut events = host.core.hub.subscribe("ssh", None).await.unwrap();
    assert_eq!(events.take_snapshot().unwrap().0, b"{}");
    let mut seen = String::new();

    let saved = save(&app, config("db", pb::SshSaveMode::SSH_SAVE_MODE_FOREVER), SECRET).await.unwrap();
    assert!(saved.has_secret && saved.port == 22 && saved.created_at.is_set());
    let never = save(&app, config("asked", pb::SshSaveMode::SSH_SAVE_MODE_NEVER), "").await.unwrap();
    let provided = pb::ProvideSecretRequest { id: never.id.clone(), secret: SECRET.as_bytes().to_vec(), ..Default::default() };
    app.ssh_provide(provided).await.unwrap();
    let listed = app.ssh_list(pb::ListRequest::default()).await.unwrap();
    assert_eq!(listed.configs.len(), 2);
    let fingerprint = format!("SHA256:{}", "a".repeat(43));
    let trust = pb::TrustHostKeyRequest { id: never.id.clone(), fingerprint: fingerprint.clone(), ..Default::default() };
    let trusted = app.ssh_trust(trust).await.unwrap().config.into_option().unwrap();
    assert_eq!(trusted.trusted_host_keys, [fingerprint]);
    let read = app.ssh_get(pb::GetRequest { id: saved.id.clone(), ..Default::default() }).await.unwrap();
    let copy = pb::DuplicateRequest { id: saved.id.clone(), ..Default::default() };
    let copy = app.ssh_duplicate(copy).await.unwrap();
    let removal = pb::DeleteRequest { id: saved.id.clone(), ..Default::default() };
    let removed = app.ssh_delete(removal).await.unwrap();
    assert!(removed.deleted);
    seen.push_str(&format!("{saved:?}{never:?}{listed:?}{read:?}{copy:?}{removed:?}"));

    host.core.vault.lock();
    let listed = app.ssh_list(pb::ListRequest::default()).await.unwrap();
    assert!(listed.details_withheld);
    let left = &listed.configs[0];
    assert!(!left.id.is_empty() && !left.name.is_empty() && left.host.is_empty() && left.user.is_empty() && !left.created_at.is_set());

    let mut kinds = Vec::new();
    while let Some(Some(event)) = events.next().now_or_never() {
        kinds.push(event.kind);
        seen.push_str(&String::from_utf8_lossy(&event.payload));
    }
    assert_eq!(kinds, ["config_saved", "config_saved", "host_key_trusted", "config_duplicated", "config_deleted"]);
    seen.push_str(&host.log());
    assert!(!seen.contains(SECRET), "the secret left the host");
    host.stop().await;
}

#[tokio::test]
async fn only_the_app_client_manages_configurations() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    for kind in [hostpb::ClientKind::CLIENT_KIND_CLI, hostpb::ClientKind::CLIENT_KIND_TUI] {
        let other = host.client(kind).await;
        let refused = save(&other, config("db", pb::SshSaveMode::SSH_SAVE_MODE_NEVER), "").await.unwrap_err();
        assert_eq!(refused.code, "permission_denied");
        assert_eq!(refused.host_message.as_deref(), Some("only the app client may manage SSH configurations"));
        assert_eq!(other.ssh_list(pb::ListRequest::default()).await.unwrap_err().code, "permission_denied");
        assert_eq!(other.ssh_trust(pb::TrustHostKeyRequest::default()).await.unwrap_err().code, "permission_denied");
    }
    let stranger = host.connect().await;
    assert!(stranger.ssh_list(pb::ListRequest::default()).await.is_err(), "a connection that said no hello");
    let listed = app.ssh_list(pb::ListRequest::default()).await.unwrap();
    assert!(listed.configs.is_empty());
    // A refusal of the service is sent under the name of the operation, as the Go host sends it.
    let refused =
        save(&app, pb::SshConfig { host: "-o".to_owned(), ..config("db", pb::SshSaveMode::SSH_SAVE_MODE_NEVER) }, "").await.unwrap_err();
    assert_eq!(refused.code, "invalid_argument");
    assert_eq!(refused.host_message.as_deref(), Some("save ssh configuration"));
    host.stop().await;
}

/// The messages of a test of the configuration `id`, in the order they were streamed.
async fn tested(host: &Host, id: &str) -> Vec<Value> {
    let request = super::callers::envelope(&format!(r#"{{"id":"{id}"}}"#));
    let procedure = "fugue.ssh.v1.SshConfigService/Test";
    let answer = super::callers::ask(host, Some("CLIENT_KIND_APP"), procedure, "application/connect+json", &request).await;
    assert!(!answer.contains(SECRET), "{answer}");
    let starts = |start| answer.match_indices(start).map(|(at, _)| at);
    let mut starts: Vec<usize> = starts(r#"{"step":{"#).chain(starts(r#"{"result":"#)).collect();
    starts.sort_unstable();
    let message = |at| serde_json::Deserializer::from_str(&answer[at..]).into_iter::<Value>().next().unwrap().unwrap();
    starts.into_iter().map(message).collect()
}

/// `STEP status` of every step before the result, which is last.
fn steps(messages: &[Value]) -> (Vec<String>, &Value) {
    let (last, before) = messages.split_last().unwrap();
    let word = |value: &Value, prefix: &str| value.as_str().unwrap().trim_start_matches(prefix).to_owned();
    let step = |message: &Value| {
        let step = &message["step"];
        assert_eq!(step["hop"], "SSH_HOP_TARGET", "{message}");
        format!("{} {}", word(&step["step"], "SSH_STEP_"), word(&step["status"], "SSH_STEP_STATUS_"))
    };
    (before.iter().map(step).collect(), &last["result"])
}

/// A test of a connection is a stream: each step as it ends, and the result last. What the owner
/// trusts is the fingerprint the stream gave.
#[tokio::test(flavor = "multi_thread")]
async fn a_test_streams_the_host_key_the_owner_then_trusts_and_the_result() {
    let client_key = ed25519(7);
    let options = Options { authorized: Some(client_key.public_key().clone()), ..Options::default() };
    let server = Fake::start(options).await;
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    // A key file others may read, which the result warns of, sealed with a saved passphrase.
    let sealed = client_key.encrypt(&mut russh::keys::key::safe_rng(), SECRET).unwrap();
    let ssh = host.dir.join("home/.ssh");
    fs::create_dir_all(&ssh).unwrap();
    fs::write(ssh.join("id"), sealed.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    fs::set_permissions(ssh.join("id"), fs::Permissions::from_mode(0o644)).unwrap();
    let keyed = pb::SshConfig {
        host: "127.0.0.1".to_owned(),
        port: u32::from(server.port),
        auth: pb::SshAuth::SSH_AUTH_KEY_FILE.into(),
        key_path: "~/.ssh/id".to_owned(),
        ..config("db", pb::SshSaveMode::SSH_SAVE_MODE_FOREVER)
    };
    let id = save(&app, keyed, SECRET).await.unwrap().id;
    let trust = async |fingerprint: &str| {
        let request = pb::TrustHostKeyRequest { id: id.clone(), fingerprint: fingerprint.to_owned(), ..Default::default() };
        app.ssh_trust(request).await.unwrap().config.into_option().unwrap().trusted_host_keys
    };

    let unknown = tested(&host, &id).await;
    let (before, result) = steps(&unknown);
    let reached = ["DNS RUNNING", "DNS OK", "TCP RUNNING", "TCP OK", "HANDSHAKE RUNNING", "HANDSHAKE OK", "HOST_KEY RUNNING"];
    assert_eq!(before, [&reached[..], &["HOST_KEY FAILED"]].concat());
    let failed = &result["failed"];
    assert_eq!((&failed["errorCode"], &result["ok"]), (&json!("ssh.host_key_unknown"), &Value::Null), "{result}");
    assert_eq!(failed, &unknown[unknown.len() - 2]["step"]);
    let fingerprint = failed["fingerprint"].as_str().unwrap().to_owned();
    assert_eq!(fingerprint, server.fingerprint());

    let other = format!("SHA256:{}", "a".repeat(43));
    assert_eq!(trust(&other).await, std::slice::from_ref(&other));
    let changed = tested(&host, &id).await;
    let failed = &steps(&changed).1["failed"];
    assert_eq!(failed["errorCode"], "ssh.host_key_changed");
    assert_eq!((&failed["fingerprint"], &failed["knownFingerprints"]), (&json!(fingerprint), &json!([other])));

    assert_eq!(trust(&fingerprint).await.last(), Some(&fingerprint));
    let passed = tested(&host, &id).await;
    let (before, result) = steps(&passed);
    let after = ["HOST_KEY OK", "AUTH RUNNING", "AUTH OK", "CHANNEL RUNNING", "CHANNEL OK"];
    assert_eq!(before, [&reached[..], &after[..]].concat());
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["failed"], Value::Null);
    assert_eq!(result["warnings"], json!(["key_file_mode_wider_than_0600"]), "{result}");
    host.stop().await;
}

/// Every field of a candidate and of an issue the importer finds reaches the caller.
#[tokio::test]
async fn the_hosts_of_the_users_ssh_config_are_offered_with_what_was_left_out() {
    let host = Host::start(Setup::default()).await;
    std::fs::create_dir_all(host.path("home/.ssh")).unwrap();
    let text =
        "Host db\n  HostName db.test\n  Port 2222\n  User deploy\n  IdentityFile ~/.ssh/key\n  ProxyJump bastion\n  ProxyCommand nc x 22\n";
    std::fs::write(host.path("home/.ssh/config"), text).unwrap();

    let procedure = "fugue.ssh.v1.SshConfigService/ImportCandidates";
    let (code, answer) = super::callers::answered(&host, "CLIENT_KIND_APP", procedure, "{}").await;
    assert_eq!(code, "ok", "{answer}");
    let found: Value = serde_json::from_str(&answer[answer.find('{').unwrap()..=answer.rfind('}').unwrap()]).unwrap();
    let key = host.path("home/.ssh/key").to_string_lossy().into_owned();
    let want = json!({
        "candidates": [{ "alias": "db", "host": "db.test", "port": 2222, "user": "deploy", "keyPath": key, "proxyJump": "bastion" }],
        // The seventh line of the first file read.
        "issues": [{ "line": 7, "reason": "proxy_command_skipped" }],
    });
    assert_eq!(found, want);
    host.stop().await;
}
