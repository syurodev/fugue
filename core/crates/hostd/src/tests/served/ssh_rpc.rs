//! `SshConfigService` over the socket: who may call it, what leaves the host and what the `ssh`
//! topic says.

use fugue_proto::generated::fugue::ssh::v1 as pb;
use fugue_rpc::CallError;
use futures::FutureExt;

use super::*;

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

/// A test of a connection is a stream: each step as it ends, and the result last.
#[tokio::test(flavor = "multi_thread")]
async fn a_test_of_a_connection_streams_its_steps_and_its_result() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    // Nothing listens on port 1.
    let unreachable = pb::SshConfig { host: "127.0.0.1".to_owned(), port: 1, ..config("db", pb::SshSaveMode::SSH_SAVE_MODE_FOREVER) };
    let saved = save(&app, unreachable, SECRET).await.unwrap();
    let message = format!(r#"{{"id":"{}"}}"#, saved.id);
    let mut envelope = vec![0];
    envelope.extend(u32::try_from(message.len()).unwrap().to_be_bytes());
    envelope.extend(message.as_bytes());
    let procedure = "fugue.ssh.v1.SshConfigService/Test";
    let answer = super::callers::ask(&host, Some("CLIENT_KIND_APP"), procedure, "application/connect+json", &envelope).await;
    let failed = r#"{"step":"SSH_STEP_TCP","hop":"SSH_HOP_TARGET","status":"SSH_STEP_STATUS_FAILED","errorCode":"ssh.connect_failed"}"#;
    for message in [
        r#"{"step":{"step":"SSH_STEP_DNS","hop":"SSH_HOP_TARGET","status":"SSH_STEP_STATUS_OK"}}"#.to_owned(),
        format!(r#"{{"step":{failed}}}"#),
        format!(r#"{{"result":{{"failed":{failed}}}}}"#),
    ] {
        assert!(answer.contains(&message), "no {message} in {answer}");
    }
    assert!(!answer.contains(SECRET), "{answer}");
    host.stop().await;
}
