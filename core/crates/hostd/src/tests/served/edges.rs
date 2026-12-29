//! The smaller refusals of each service, over the socket: what names nothing, what is over its
//! bounds and what needs a part of the request that is not there.

use serde_json::{json, Value};

use super::callers::answered;
use super::memory_rpc::{accepted, workspace};
use super::refusals::{all_are_refused, Refusal};
use super::*;

const APP: &str = "CLIENT_KIND_APP";
const SECRETS: &str = "fugue.secrets.v1.SecretService/";
const WORKSPACES: &str = "fugue.workspace.v1.WorkspaceService/";

fn row(service: &'static str, method: &'static str, request: &Value, code: &'static str, message: &'static str) -> Refusal {
    (service, method, request.to_string(), code, message)
}

/// With no keyring and with a locked one alike, a secret is neither written nor deleted.
#[tokio::test(flavor = "multi_thread")]
async fn a_vault_that_is_not_open_changes_no_secret() {
    for keyring in [false, true] {
        let host = Host::start(Setup { keyring, ..Setup::default() }).await;
        let secret = |method, request: Value, code, message| row(SECRETS, method, &request, code, message);
        let put = |command: &str, kind: Value| json!({ "commandId": command, "scopeKind": kind, "name": "n", "value": "dg==" });
        let global = || json!("SECRET_SCOPE_KIND_GLOBAL");
        let unknown_kind = "unknown secret scope_kind";
        all_are_refused(
            &host,
            APP,
            vec![
                secret("PutSecret", put("c1", global()), "failed_precondition", "put secret"),
                secret("DeleteSecret", json!({ "commandId": "c2", "secretId": "none" }), "failed_precondition", "delete secret"),
                secret("PutSecret", put("c3", json!(9)), "invalid_argument", unknown_kind),
                secret("ListSecrets", json!({ "scopeKind": 9 }), "invalid_argument", unknown_kind),
                row("fugue.vault.v1.VaultService/", "UnlockWithRecovery", &json!({}), "invalid_argument", "vault secret is required"),
            ],
        )
        .await;
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_names_nothing_is_refused_by_accounts_imports_and_work_items() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let account = |method, request: Value, code, message| row("fugue.accounts.v1.AccountService/", method, &request, code, message);
    let memory = |method, request: Value, code, message| row("fugue.memory.v1.MemoryService/", method, &request, code, message);
    let work = |request: Value, message| row("fugue.workitems.v1.WorkItemService/", "ListWorkItems", &request, "invalid_argument", message);
    let preview = |workspace: &str| json!({ "workspaceId": workspace, "content": "eA==" });
    all_are_refused(
        &host,
        APP,
        vec![
            account("StartLogin", json!({}), "failed_precondition", "the vendor is not supported yet"),
            account("CancelLogin", json!({}), "not_found", "no login is running for "),
            account(
                "CheckAccounts",
                json!({ "vendors": ["VENDOR_UNSPECIFIED"] }),
                "invalid_argument",
                "unknown vendor for an account check",
            ),
            memory("PreviewImport", preview(" "), "invalid_argument", "workspace_id is required"),
            memory("PreviewImport", preview("none"), "not_found", "workspace was not found"),
            memory(
                "PreviewImport",
                json!({ "workspaceId": id }),
                "invalid_argument",
                "memory import file must begin with YAML frontmatter (---)",
            ),
            memory("ApplyImport", json!({ "workspaceId": id }), "invalid_argument", "workspace_id and preview_id are required"),
            memory(
                "ApplyImport",
                json!({ "workspaceId": id, "previewId": "none" }),
                "failed_precondition",
                "import preview not found or expired",
            ),
            work(json!({ "view": 9 }), "unknown list view"),
            work(json!({ "statusCategory": 9 }), "unknown status_category"),
        ],
    )
    .await;
    host.stop().await;
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_change_that_cannot_be_meant_is_refused() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let got = accepted(&host, WORKSPACES, "GetWorkspace", &json!({ "id": id })).await;
    let hash = got["workspace"]["configHash"].clone();
    let other = host.dir.join("other");
    fs::DirBuilder::new().mode(0o700).create(&other).unwrap();

    let at = |method, request: Value, code, message| row(WORKSPACES, method, &request, code, message);
    let root =
        |name: &str, path: &str, access: &str| json!({ "id": id, "name": name, "path": path, "access": access, "expectedHash": hash });
    let other = other.to_str().unwrap();
    let invalid_root = "workspace root is invalid";
    let update = |toml: &[u8], hash: &Value| json!({ "id": id, "rawToml": base64(toml), "expectedHash": hash });
    let patch = json!({ "dottedKey": "name", "op": "CONFIG_PATCH_OP_SET", "value": "n" });
    all_are_refused(
        &host,
        APP,
        vec![
            at("CreateWorkspace", json!({}), "invalid_argument", invalid_root),
            at("GetWorkspace", json!({ "id": "missing" }), "not_found", "workspace was not found"),
            at(
                "PatchWorkspaceConfig",
                json!({ "workspaceId": id, "expectedHash": hash, "patches": [patch] }),
                "invalid_argument",
                "command_id is required",
            ),
            at(
                "PatchWorkspaceConfig",
                json!({ "commandId": "p1", "workspaceId": id, "expectedHash": hash }),
                "invalid_argument",
                "config patch count must be between 1 and 64",
            ),
            at(
                "UpdateWorkspaceConfig",
                update(b"name = 1\n", &hash),
                "invalid_argument",
                "workspace configuration is invalid at key name (line 1, column 8)",
            ),
            at(
                "UpdateWorkspaceConfig",
                update(b"name = \"x\"\n", &json!("old")),
                "failed_precondition",
                "workspace configuration changed since it was reviewed",
            ),
            at(
                "UpdateWorkspaceConfig",
                update(&vec![0; 256 * 1024 + 1], &hash),
                "resource_exhausted",
                "request body size exceeds limit 262149",
            ),
            at("AddRoot", root("x", "/nowhere-at-all", "rw"), "not_found", "workspace root is missing"),
            at("AddRoot", root("x", other, "all"), "invalid_argument", invalid_root),
            at("AddRoot", root("repo", other, "rw"), "invalid_argument", invalid_root),
            at("RemoveRoot", json!({ "id": id, "name": "nobody", "expectedHash": hash }), "invalid_argument", invalid_root),
            at(
                "UpdateRoot",
                json!({ "id": id, "name": "nobody", "newName": "c", "access": "ro", "expectedHash": hash }),
                "invalid_argument",
                invalid_root,
            ),
        ],
    )
    .await;
    let checked = accepted(&host, WORKSPACES, "ValidateConfig", &json!({ "id": id, "rawToml": base64(b"name = 1\n") })).await;
    let issue = json!([{ "key": "name", "line": "1", "column": "8", "message": "invalid configuration" }]);
    assert_eq!(checked["issues"], issue);
    let checked = accepted(&host, WORKSPACES, "ValidateConfig", &json!({ "id": id, "rawToml": base64(b"name = \"ok\"\n") })).await;
    assert_eq!(checked, json!({}));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_call_without_its_command_version_or_window_is_refused() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let file = |extra: Value| {
        let mut request = json!({ "workspaceId": id, "rootName": "repo", "path": "a.txt" });
        for (name, value) in extra.as_object().unwrap() {
            request[name] = value.clone();
        }
        request
    };
    let at = |method, request: Value, code, message| row(WORKSPACES, method, &request, code, message);
    let needs = "command_id and base_version are required";
    let data = host.dir.join("data/fugue.db");
    let read = accepted(&host, WORKSPACES, "ReadWorkspaceFile", &file(json!({ "line": -1, "limit": -1 }))).await;
    assert_eq!(read["content"], "alpha");
    let write = file(json!({ "commandId": "w1", "baseVersion": read["version"], "content": base64(b"beta\n") }));
    accepted(&host, WORKSPACES, "WriteWorkspaceFile", &write).await;
    let other_content = file(json!({ "commandId": "w1", "baseVersion": read["version"], "content": base64(b"gamma\n") }));
    all_are_refused(
        &host,
        APP,
        vec![
            at("SetOpenFiles", json!({}), "invalid_argument", "window_id is required"),
            at("ReadTurnBaseline", file(json!({})), "invalid_argument", "session_id is required"),
            at("WriteWorkspaceFile", file(json!({ "baseVersion": "0" })), "invalid_argument", needs),
            at("WriteWorkspaceFile", file(json!({ "commandId": "w2" })), "invalid_argument", needs),
            at("WriteWorkspaceFile", other_content, "invalid_argument", "command_id was already used for a different command"),
            at(
                "CreateWorkspaceFile",
                json!({}),
                "unimplemented",
                "method not found: fugue.workspace.v1.WorkspaceService/CreateWorkspaceFile",
            ),
            at("ReadLocalFile", json!({ "workspaceId": id, "path": data }), "permission_denied", "workspace path is not allowed"),
        ],
    )
    .await;
    assert_eq!(fs::read_to_string(host.dir.join("repo/a.txt")).unwrap(), "beta\n");
    host.stop().await;
}
