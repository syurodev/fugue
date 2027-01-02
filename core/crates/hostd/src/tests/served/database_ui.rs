//! A connection form filled by an agent, through the served host: the tool of the session, the
//! checks and the stream the app watches.

use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use serde_json::{json, Value as Json};

use super::callers::{envelope, hello, send};
use super::ui::{host, SESSION};
use super::*;

/// The event of the stream: the JSON between the frame's head and what follows it.
fn event(message: &str) -> Json {
    let from = message.find('{').unwrap();
    serde_json::Deserializer::from_str(&message[from..]).into_iter::<Json>().next().unwrap().unwrap()["event"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prefill_of_the_agent_reaches_the_watching_app_with_the_vault_state_it_was_made_in() {
    let host = host().await;
    let mut stream = hello(&host, Some("CLIENT_KIND_APP")).await;
    let watch = envelope(r#"{"workspaceId":"w1","screens":["database.connection"]}"#);
    send(&mut stream, "fugue.uiactions.v1.UiActionsService/Watch", "application/connect+json", "", &watch).await;
    let head = whole::head(&mut stream).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");

    let tokens = host.core.vendors.tokens();
    let (token, _grant) = tokens.mint(SESSION, "assistant", "w1").unwrap();
    let binding = tokens.verify(&token).unwrap();
    let (group, name) = tokens.groups().find("assistant", "fugue_ui_prefill").unwrap();
    let draft = json!({
        "name": "shop", "engine": "postgres", "host": "db.shop.test", "port": 5433, "database": "shop", "user": "reader",
        "ssl_mode": "verify-full", "ca_path": "~/shop-ca.pem", "comment": "read only"
    });
    let arguments = json!({"screen": "database.connection", "draft": draft}).to_string().into_bytes();
    let outcome = group.call(&binding, name, arguments, tokio_util::sync::CancellationToken::new()).await;
    let answer: Json = serde_json::from_str(&outcome.text).unwrap();
    assert_eq!((answer["status"].as_str(), outcome.is_error), (Some("delivered"), false), "{answer}");

    let event = event(&whole::message(&mut stream).await);
    assert_eq!((event["screen"].as_str(), event["load"].as_str()), (Some("database.connection"), Some("UI_LOAD_ON_CLICK")), "{event}");
    let filled: Vec<_> = event["draft"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| (value["name"].as_str().unwrap(), value["value"].as_str().unwrap(), value["role"].as_str().unwrap_or_default()))
        .collect();
    let (endpoint, trusted) = ("UI_FIELD_ROLE_ENDPOINT", "UI_FIELD_ROLE_TRUST_ANCHOR");
    let want = [
        ("name", "shop", ""),
        ("engine", "postgres", endpoint),
        ("host", "db.shop.test", endpoint),
        ("port", "5433", endpoint),
        ("database", "shop", endpoint),
        ("user", "reader", endpoint),
        ("ssl_mode", "verify-full", endpoint),
        ("ca_path", "~/shop-ca.pem", trusted),
        ("comment", "read only", ""),
    ];
    assert_eq!(filled, want);
    let status = host.app().await.vault_status(vaultpb::GetStatusRequest::default()).await.unwrap().status.into_option().unwrap();
    assert!(!status.incarnation.is_empty() && status.revision > 0);
    assert_eq!(event["vaultIncarnation"].as_str(), Some(status.incarnation.as_str()), "{event}");
    assert_eq!(event["vaultRevision"].as_str(), Some(status.revision.to_string().as_str()), "{event}");
    drop(stream);
    host.stop().await;
}
