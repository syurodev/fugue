//! The secret store as a client reaches it.

use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::Sequence;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::secrets::v1 as pb;
use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use fugue_rpc::{encode_message, CallError};
use fugue_secretstore::{Owner, SecretStore};
use fugue_storage::db_error;

use super::{Client, Host, Setup, DEADLINE};
use crate::events::Cursor;

/// What must be found nowhere but in the store, sealed.
const CANARY: &str = "canary-value-7f3a9c";

fn request(command: &str, name: &str, value: &[u8]) -> pb::PutSecretRequest {
    pb::PutSecretRequest {
        command_id: command.to_owned(),
        scope_kind: pb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
        name: name.to_owned(),
        value: value.to_vec(),
        ..Default::default()
    }
}

async fn list(client: &Client) -> Vec<pb::SecretMeta> {
    client.list_secrets(pb::ListSecretsRequest::default()).await.unwrap().secrets
}

fn code(result: Result<pb::PutSecretResponse, CallError>) -> (&'static str, String) {
    let error = result.unwrap_err();
    (error.code, error.host_message.unwrap_or_default())
}

async fn started(keyring: bool) -> (Host, Client) {
    let host = Host::start(Setup { keyring, ..Default::default() }).await;
    let app = host.app().await;
    if keyring {
        host.unlock(&app).await;
    }
    (host, app)
}

/// Every answer, event and log line of every call, searched for the value.
#[tokio::test]
async fn a_value_is_in_no_answer_error_event_or_log() {
    let (host, app) = started(true).await;
    let mut events = host.core.hub.subscribe("secrets", None).await.unwrap();
    let (snapshot, _) = events.take_snapshot().unwrap();
    let mut seen = String::from_utf8(snapshot).unwrap();
    let mut answer = |text: String| seen.push_str(&text);

    let value = CANARY.as_bytes();
    let stored = app.put_secret(request("c1", "api", value)).await.unwrap();
    answer(String::from_utf8_lossy(&encode_message(&stored)).into_owned());
    let repeated = app.put_secret(request("c1", "api", value)).await.unwrap();
    answer(String::from_utf8_lossy(&encode_message(&repeated)).into_owned());
    let listed = app.list_secrets(pb::ListSecretsRequest::default()).await.unwrap();
    answer(String::from_utf8_lossy(&encode_message(&listed)).into_owned());

    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    let oversized = CANARY.repeat(64 * 1024 / CANARY.len() + 1);
    let unspecified = pb::PutSecretRequest { scope_kind: Default::default(), ..request("c5", "api", value) };
    for refused in [
        cli.put_secret(request("c2", "api", value)).await,
        app.put_secret(request("c1", "other", value)).await,
        app.put_secret(request("c3", "bad name!", value)).await,
        app.put_secret(request("c4", "api", oversized.as_bytes())).await,
        app.put_secret(unspecified).await,
        app.put_secret(request("", "api", value)).await,
    ] {
        answer(format!("{:?}", refused.unwrap_err()));
    }
    let huge = app.put_secret(request("c6", "api", CANARY.repeat(16 * 1024).as_bytes())).await;
    let huge = huge.unwrap_err();
    assert_eq!(huge.code, "resource_exhausted");
    answer(format!("{huge:?}"));
    host.core.vault.lock();
    answer(format!("{:?}", app.put_secret(request("c7", "api", value)).await.unwrap_err()));

    let gone =
        pb::DeleteSecretRequest { command_id: "d1".to_owned(), secret_id: listed.secrets[0].secret_id.clone(), ..Default::default() };
    host.unlock(&app).await;
    let deleted = app.delete_secret(gone).await.unwrap();
    assert!(deleted.deleted);
    for _ in 0..2 {
        let event = events.next().await.unwrap();
        answer(String::from_utf8(event.payload.to_vec()).unwrap());
    }
    answer(host.log());
    assert!(!seen.contains(CANARY), "{seen}");
    assert!(!seen.contains("canary"), "{seen}");
    host.stop().await;
}

#[tokio::test]
async fn only_the_app_reaches_the_secrets_and_only_after_hello() {
    let (host, app) = started(true).await;
    app.put_secret(request("c1", "api", CANARY.as_bytes())).await.unwrap();
    let denied = ("permission_denied", "only the app client may access the secret store".to_owned());
    for kind in [hostpb::ClientKind::CLIENT_KIND_CLI, hostpb::ClientKind::CLIENT_KIND_TUI, hostpb::ClientKind::CLIENT_KIND_APP_BACKGROUND] {
        let other = host.client(kind).await;
        assert_eq!(code(other.put_secret(request("c2", "api", b"0123456789")).await), denied);
        let listed = other.list_secrets(pb::ListSecretsRequest::default()).await;
        assert_eq!(listed.unwrap_err().code, "permission_denied");
        let removed = other.delete_secret(pb::DeleteSecretRequest::default()).await;
        assert_eq!(removed.unwrap_err().code, "permission_denied");
    }
    let stranger = host.connect().await;
    assert_eq!(code(stranger.put_secret(request("c3", "api", b"0123456789")).await).0, "permission_denied");
    let listed = stranger.list_secrets(pb::ListSecretsRequest::default()).await;
    assert_eq!(listed.unwrap_err().code, "permission_denied");
    assert_eq!(list(&app).await.len(), 1);
    host.stop().await;
}

/// The next text the host writes is already masked when the change is answered.
#[tokio::test]
async fn a_new_and_a_changed_value_are_masked_when_the_put_is_answered() {
    let (host, app) = started(true).await;
    let mask = host.core.transcripts.mask();
    mask.ready().await.unwrap();
    assert_eq!(mask.redact("say first-value-1234"), "say first-value-1234");

    app.put_secret(request("c1", "api", b"first-value-1234")).await.unwrap();
    assert!(!mask.redact("say first-value-1234").contains("first-value-1234"));

    app.put_secret(request("c2", "api", b"second-value-5678")).await.unwrap();
    assert!(!mask.redact("say second-value-5678").contains("second-value-5678"));
    assert_eq!(mask.redact("say first-value-1234"), "say first-value-1234");
    host.stop().await;
}

#[tokio::test]
async fn two_changes_at_once_are_both_masked_and_announced_in_order() {
    let (host, app) = started(true).await;
    let mut events = host.core.hub.subscribe("secrets", None).await.unwrap();
    events.take_snapshot().unwrap();
    let other = host.app().await;
    let (one, two) = tokio::join!(
        app.put_secret(request("c1", "one", b"value-of-one-1234")),
        other.put_secret(request("c2", "two", b"value-of-two-5678"))
    );
    one.unwrap();
    two.unwrap();
    let text = host.core.transcripts.mask().redact("value-of-one-1234 value-of-two-5678").into_owned();
    assert!(!text.contains("value-of"), "{text}");
    assert_eq!((events.next().await.unwrap().seq, events.next().await.unwrap().seq), (1, 2));
    assert!(!events.resync_required());

    // The same name at once: one record, and the value it ended with is masked.
    let (first, second) = tokio::join!(
        app.put_secret(request("c3", "three", b"contender-aaaa-1111")),
        other.put_secret(request("c4", "three", b"contender-bbbb-2222"))
    );
    assert_eq!(first.unwrap().secret.secret_id, second.unwrap().secret.secret_id);
    assert_eq!(list(&app).await.len(), 3);
    let secret_id = list(&app).await.iter().find(|s| s.name == "three").unwrap().secret_id.clone();
    let kept =
        SecretStore::new(Arc::clone(&host.core.store), host.core.vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("read")));
    let value = kept.open(Owner::User, &secret_id).await.unwrap();
    let value = String::from_utf8(value.reveal().clone()).unwrap();
    assert!(!host.core.transcripts.mask().redact(&value).contains(&value));
    host.stop().await;
}

/// A rebuild that fails leaves no text shown as it is.
#[tokio::test]
async fn an_unreadable_store_after_a_change_withholds_everything() {
    let (host, app) = started(true).await;
    app.put_secret(request("c1", "api", CANARY.as_bytes())).await.unwrap();
    let mask = host.core.transcripts.mask();
    let before = mask.generation();
    let rename = |sql: &'static str| host.core.store.call(move |conn| conn.execute_batch(sql).map_err(|e| db_error("rename", e)));
    rename("ALTER TABLE secret_records RENAME TO secret_records_gone").await.unwrap();
    assert!(mask.reread().await.is_err());
    assert_eq!(mask.redact("an ordinary line"), "[withheld]");
    assert_ne!(mask.generation(), before);
    rename("ALTER TABLE secret_records_gone RENAME TO secret_records").await.unwrap();
    mask.ready().await.unwrap();
    assert_eq!(mask.redact("an ordinary line"), "an ordinary line");
    assert!(!mask.redact(CANARY).contains(CANARY));
    host.stop().await;
}

/// Metadata is listed while locked; a put that a lock overtakes stores nothing.
#[tokio::test]
async fn a_vault_that_locks_during_a_put_or_a_listing_gives_nothing_away() {
    let (host, app) = started(true).await;
    app.put_secret(request("c1", "kept", CANARY.as_bytes())).await.unwrap();
    let (held, release) = tokio::sync::oneshot::channel();
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let store = Arc::clone(&host.core.store);
    let holding = tokio::spawn(async move {
        store
            .call(move |_| {
                let _ = held.send(());
                let _ = gate.recv();
                Ok(())
            })
            .await
    });
    release.await.unwrap();
    let other = host.app().await;
    let late = tokio::spawn(async move { other.put_secret(request("c2", "late", b"value-of-late-1234")).await });
    let listing = host.app().await;
    let listed = tokio::spawn(async move { list(&listing).await });
    app.lock(vaultpb::LockRequest::default()).await.unwrap();
    go.send(()).unwrap();
    holding.await.unwrap().unwrap();
    assert!(late.await.unwrap().is_err());
    let names: Vec<String> = listed.await.unwrap().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["kept"]);
    assert_eq!(list(&app).await.len(), 1);
    host.stop().await;
}

#[tokio::test]
async fn a_client_from_before_the_first_secret_change_is_sent_the_snapshot_once_it_is_gone() {
    let (host, app) = started(true).await;
    app.put_secret(request("c1", "one", b"first-value-628")).await.unwrap();
    app.put_secret(request("c2", "two", b"second-value-628")).await.unwrap();
    let incarnation = host.core.hub.incarnation().to_owned();
    let from = |sequence| Some(Cursor { topic: "secrets", incarnation: &incarnation, sequence });
    let mut whole = host.core.hub.subscribe("secrets", from(0)).await.unwrap();
    assert!(whole.take_snapshot().is_none());
    assert_eq!(whole.next().await.unwrap().seq, 1);

    let prune = "DELETE FROM secret_events WHERE seq = 1";
    host.core.store.call(move |conn| conn.execute(prune, []).map_err(|err| db_error("prune", err))).await.unwrap();
    let mut late = host.core.hub.subscribe("secrets", from(0)).await.unwrap();
    assert_eq!(late.take_snapshot().map(|(_, seq)| seq), Some(2));
    // Who saw the first change misses nothing.
    let mut after = host.core.hub.subscribe("secrets", from(1)).await.unwrap();
    assert!(after.take_snapshot().is_none());
    assert_eq!(after.next().await.unwrap().seq, 2);
    host.stop().await;
}

/// A connection keeps the principal of its first hello: a later one as the app changes neither
/// what it may do nor what is counted.
#[tokio::test]
async fn a_second_hello_on_a_leased_connection_changes_nothing() {
    let (host, app) = started(true).await;
    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    let status = || async {
        let request = hostpb::HostStatusRequest::default();
        let answer = app.0.unary::<_, hostpb::HostStatusResponse>("/fugue.host.v1.HostService/HostStatus", request, Some(DEADLINE));
        answer.await.unwrap().clients.into_option().unwrap()
    };
    let before = status().await;
    let again = hostpb::HelloRequest {
        client_name: "served-test".to_owned(),
        supported_api_versions: vec!["v1".to_owned()],
        client_kind: hostpb::ClientKind::CLIENT_KIND_APP.into(),
        ..Default::default()
    };
    let refused = cli.hello(again).await.unwrap_err();
    assert_eq!(
        (refused.code, refused.host_message.as_deref()),
        ("failed_precondition", Some("this connection already negotiated a hello"))
    );
    assert_eq!(status().await, before);
    assert_eq!(code(cli.put_secret(request("c1", "api", b"value")).await).0, "permission_denied");
    assert!(list(&app).await.is_empty());
    host.stop().await;
}

/// What a client is told of a secret, what the list filters by and what the topic announces.
#[tokio::test]
async fn a_workspace_secret_is_listed_by_its_scope_and_announced() {
    let (host, app) = started(true).await;
    let mut events = host.core.hub.subscribe("secrets", None).await.unwrap();
    events.take_snapshot().unwrap();
    let workspace = pb::SecretScopeKind::SECRET_SCOPE_KIND_WORKSPACE;
    let put = pb::PutSecretRequest {
        scope_kind: workspace.into(),
        scope_id: "ws-1".to_owned(),
        description: "the deploy key".to_owned(),
        ..request("c1", "api", b"value")
    };
    let stored = app.put_secret(put).await.unwrap().secret.into_option().unwrap();
    assert_eq!(stored.scope_kind.as_known(), Some(workspace));
    assert_eq!((stored.scope_id.as_str(), stored.name.as_str(), stored.description.as_str()), ("ws-1", "api", "the deploy key"));
    assert!(stored.created_at.seconds > 0 && stored.updated_at.seconds >= stored.created_at.seconds);
    let global = app.put_secret(request("c2", "other", b"value")).await.unwrap().secret.into_option().unwrap();

    let listed = async |kind: pb::SecretScopeKind, id: &str| {
        let request = pb::ListSecretsRequest { scope_kind: kind.into(), scope_id: id.to_owned(), ..Default::default() };
        app.list_secrets(request).await.unwrap().secrets
    };
    assert_eq!(listed(workspace, "ws-1").await, std::slice::from_ref(&stored));
    assert_eq!(listed(pb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL, "").await, std::slice::from_ref(&global));
    assert!(listed(workspace, "ws-2").await.is_empty());

    let delete = pb::DeleteSecretRequest { command_id: "c3".to_owned(), secret_id: stored.secret_id.clone(), ..Default::default() };
    app.delete_secret(delete).await.unwrap();
    let mut announced = Vec::new();
    for _ in 0..3 {
        let event = events.next().await.unwrap();
        announced.push((event.kind, String::from_utf8(event.payload.to_vec()).unwrap()));
    }
    let scoped = format!(r#"{{"secret_id":"{}","scope_kind":"workspace","scope_id":"ws-1","name":"api"}}"#, stored.secret_id);
    let plain = format!(r#"{{"secret_id":"{}","scope_kind":"global","name":"other"}}"#, global.secret_id);
    assert_eq!(announced, [("secret_put", scoped.clone()), ("secret_put", plain), ("secret_deleted", scoped)]);
    host.stop().await;
}
