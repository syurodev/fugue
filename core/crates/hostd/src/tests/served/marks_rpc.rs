//! The changed-line marks over the socket, from the baselines of a real turn, the sessions of the
//! real store and the vault of the host.

use std::sync::Arc;

use fugue_snapshot::HostEnv;
use fugue_vendorstore::Session;
use serde_json::json;

use super::memory_rpc::{accepted, workspace};
use super::*;
use crate::services::snapshots::{Setup as SnapshotSetup, Snapshots};
use crate::services::vendor::TurnSnapshots;

const WORKSPACES: &str = "fugue.workspace.v1.WorkspaceService/";

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_file_is_marked_until_the_vault_locks() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let id = workspace(&host).await;
    let session = Session {
        id: "s".to_owned(),
        vendor: "claude".to_owned(),
        account_id: "account".to_owned(),
        role: "lead".to_owned(),
        state: "starting".to_owned(),
        workspace_id: id.clone(),
        ..Session::default()
    };
    host.core.transcripts.records().create_session(session).await.unwrap();

    let home = host.path("home");
    let env = HostEnv { path: std::env::var_os("PATH").unwrap(), home: Some(home), xdg_config_home: None };
    let snapshots = Snapshots::open(SnapshotSetup {
        data_dir: host.path("data"),
        private_dirs: Vec::new(),
        env,
        vars: Vec::new(),
        turn_cap: DEADLINE,
        clock: Arc::new(SystemClock),
        ids: Arc::new(Sequence::new("snap")),
        logger: Arc::clone(&host.core.logger),
        state: Arc::clone(&host.core.state),
    })
    .await
    .unwrap();
    snapshots.serve_baselines(&host.core.workspaces);
    snapshots.serve_marks(&host.core.workspaces, Arc::clone(&host.core.transcripts), host.core.vault.clone());

    let repo = std::fs::canonicalize(host.path("repo")).unwrap();
    let turn = snapshots.begin("s", &repo).await;
    std::fs::write(repo.join("a.txt"), "beta\n").unwrap();
    snapshots.end("s", "t", turn).await;

    let read = json!({ "workspaceId": id, "rootName": "repo", "path": "a.txt", "marks": true });
    let marked = accepted(&host, WORKSPACES, "ReadLocalFile", &read).await;
    assert_eq!((&marked["marks"]["status"], &marked["marks"]["sessionId"]), (&json!("ready"), &json!("s")), "{marked}");
    assert_eq!(marked["marks"]["changes"][0]["oldText"], "alpha");

    app.lock(vaultpb::LockRequest::default()).await.unwrap();
    let locked = accepted(&host, WORKSPACES, "ReadLocalFile", &read).await;
    assert_eq!((&locked["content"], &locked["marks"]["status"]), (&json!("beta"), &json!("locked")), "{locked}");
    assert!(!locked.to_string().contains("alpha"), "{locked}");
    snapshots.close(DEADLINE).await;
    drop(app);
    host.stop().await;
}
