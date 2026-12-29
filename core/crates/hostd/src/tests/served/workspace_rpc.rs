//! The roots of a workspace over the socket: a root is renamed, and the topic names each change.

use serde_json::json;

use super::memory_rpc::{accepted, workspace};
use super::*;

const WORKSPACES: &str = "fugue.workspace.v1.WorkspaceService/";

#[tokio::test(flavor = "multi_thread")]
async fn a_root_is_renamed_and_each_change_is_an_event_of_its_kind() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let stream = super::topics::subscribe(&host, r#"{"topic":"workspaces"}"#).await;
    let id = workspace(&host).await;
    let hash = accepted(&host, WORKSPACES, "GetWorkspace", &json!({ "id": id })).await["workspace"]["configHash"].clone();
    let rename = json!({ "id": id, "name": "repo", "newName": "code", "access": "ro", "expectedHash": hash });
    let renamed = accepted(&host, WORKSPACES, "UpdateRoot", &rename).await;
    let root = &renamed["workspace"]["roots"][0];
    assert_eq!((&root["name"], &root["access"]), (&json!("code"), &json!("ro")), "{renamed}");
    let remove = json!({ "id": id, "name": "code", "expectedHash": renamed["workspace"]["configHash"] });
    accepted(&host, WORKSPACES, "RemoveRoot", &remove).await;
    accepted(&host, "fugue.host.v1.HostService/", "Shutdown", &json!({ "commandId": "s" })).await;
    let events = super::topics::events(&super::topics::messages(stream).await);
    let kinds: Vec<&str> = events.iter().map(|(_, kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["created", "root_added", "root_updated", "root_removed"]);
    drop(app);
    host.stop().await;
}
