//! The app state over the socket: what a saved window and the preferences go through, and what
//! the topic says of it.

use serde_json::{json, Value};

use super::memory_rpc::{accepted, base64};
use super::refusals::{all_are_refused, Refusal};
use super::*;

const APP: &str = "CLIENT_KIND_APP";
const STATE: &str = "fugue.appstate.v1.AppStateService/";
const ONE: &str = "0198f000-0000-7000-8000-000000000001";
const TWO: &str = "0198f000-0000-7000-8000-000000000002";

#[tokio::test(flavor = "multi_thread")]
async fn a_window_is_saved_and_deleted_at_the_revision_the_caller_knows() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    let layout = base64(r#"{"schema_version":1}"#);
    let put = |command: &str, window: &str, revision: u64, layout: &str| json!({ "commandId": command, "windowId": window, "expectedRevision": revision.to_string(), "layout": layout });
    let delete = |command: &str, revision: u64| json!({ "commandId": command, "windowId": TWO, "expectedRevision": revision.to_string() });
    assert_eq!(accepted(&host, STATE, "ListWindows", &json!({})).await, json!({}));
    assert_eq!(accepted(&host, STATE, "GetPreferences", &json!({})).await, json!({}));
    for (command, window) in [("c1", ONE), ("c4", TWO)] {
        accepted(&host, STATE, "PutWindow", &put(command, window, 0, &layout)).await;
    }

    let refused = |method, request: Value, code, message| -> Refusal { (STATE, method, request.to_string(), code, message) };
    let document = "store the window layout";
    all_are_refused(
        &host,
        APP,
        vec![
            refused("PutWindow", put("", ONE, 0, &layout), "invalid_argument", "command_id is required"),
            refused("PutWindow", put("c0", "window", 0, &layout), "invalid_argument", document),
            refused("PutWindow", put("c0", ONE, 0, &base64("[]")), "invalid_argument", document),
            refused("PutWindow", put("c0", ONE, 0, &base64("{}")), "invalid_argument", document),
            refused("PutWindow", put("c1", ONE, 1, &layout), "invalid_argument", "command_id was already used for a different command"),
            refused("PutWindow", put("c2", ONE, 0, &layout), "failed_precondition", document),
            refused("DeleteWindow", delete("d0", 9), "failed_precondition", "delete the saved window"),
        ],
    )
    .await;
    let remove = delete("d1", 1);
    for _ in 0..2 {
        assert_eq!(accepted(&host, STATE, "DeleteWindow", &remove).await, json!({}));
    }
    all_are_refused(&host, APP, vec![refused("DeleteWindow", delete("d2", 1), "failed_precondition", "delete the saved window")]).await;
    let windows = accepted(&host, STATE, "ListWindows", &json!({})).await;
    assert_eq!(windows["windows"].as_array().unwrap().len(), 1, "{windows}");
    let saved = &windows["windows"][0];
    assert_eq!((&saved["windowId"], &saved["revision"], &saved["layout"]), (&json!(ONE), &json!("1"), &json!(layout)));
    assert!(saved["updatedAt"].as_str().is_some_and(|at| at.starts_with("20")), "{saved}");

    let preferences = base64(r#"{"schema_version":1,"theme":"dark"}"#);
    let put = json!({ "commandId": "p1", "preferences": preferences });
    for _ in 0..2 {
        assert_eq!(accepted(&host, STATE, "PutPreferences", &put).await, json!({ "revision": "1" }));
    }
    let stale = json!({ "commandId": "p2", "preferences": preferences });
    all_are_refused(&host, APP, vec![refused("PutPreferences", stale, "failed_precondition", "store the app preferences")]).await;
    let found = accepted(&host, STATE, "GetPreferences", &json!({})).await;
    assert_eq!(found, json!({ "revision": "1", "preferences": preferences }));
    // What a subscriber that was away is told: every change that was made, and none that was not.
    let from_the_start = r#"{"topic":"appstate","cursor":{"topic":"appstate","incarnationId":"boot"}}"#;
    let away = super::topics::subscribe(&host, from_the_start).await;
    let late = super::topics::subscribe(&host, r#"{"topic":"appstate"}"#).await;
    accepted(&host, "fugue.host.v1.HostService/", "Shutdown", &json!({ "commandId": "s" })).await;
    let changes = super::topics::events(&super::topics::messages(away).await);
    let changed = |sequence, kind: &str, payload: Value| (sequence, kind.to_owned(), payload);
    let window = |id: &str| json!({ "window_id": id, "revision": 1 });
    assert_eq!(
        changes,
        [
            changed(1, "window_put", window(ONE)),
            changed(2, "window_put", window(TWO)),
            changed(3, "window_deleted", window(TWO)),
            changed(4, "preferences_put", json!({ "revision": 1 })),
        ]
    );
    let late = super::topics::messages(late).await;
    let snapshot = &late[0]["snapshot"];
    assert_eq!(snapshot["sequence"], "4");
    let state = super::topics::decoded(&snapshot["state"]);
    assert_eq!(state["windows"].as_array().unwrap().len(), 1, "{state}");
    assert_eq!(state["preferences"]["revision"], 1);
    drop(app);
    host.stop().await;
}
