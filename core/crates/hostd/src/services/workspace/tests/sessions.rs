//! What a session asks of the workspaces, on the service itself.

use super::super::work::Lane;
use super::*;
use crate::services::vendor::{SessionWorkspaces, Unread};
use fugue_workspace::Kind;

impl Fixture {
    /// The revision, the hash last seen and the accepted one, as stored.
    async fn recorded(&self) -> (i64, String, String) {
        let read = |conn: &fugue_storage::rusqlite::Connection| {
            conn.query_row("SELECT config_revision, config_hash, accepted_config_hash FROM workspaces", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|err| fugue_storage::db_error("read the workspace", err))
        };
        self.store.call(move |conn| read(conn)).await.unwrap()
    }
}

#[tokio::test]
async fn a_session_start_records_an_outside_edit_and_refuses_an_unconfirmed_policy() {
    let fx = Fixture::new("sessions");
    let caller = fx.connect(1);
    let one = fx.with_repo(caller).await;
    // So that nothing but the session's read records the edits.
    fx.host.stop_looking().await;
    let ask = || Arc::clone(&fx.host).directory(one.id.clone(), String::new());
    let before = fx.recorded().await;

    fx.edit(&one.id, "# later");
    assert_eq!(ask().await.unwrap(), (fx.repo(), "repo".to_owned()));
    let applied = fx.recorded().await;
    assert!(applied.0 > before.0 && applied.1 != before.1 && applied.1 == applied.2, "{applied:?}");

    fx.edit(&one.id, "[policy]\nshell_allow = [\"ls *\"]");
    let refused = ask().await.unwrap_err();
    assert!(matches!(&refused, Unread::Refused(err) if err.kind == Kind::ConfigUnconfirmed), "{refused:?}");
    let pending = fx.recorded().await;
    assert!(pending.1 != applied.1 && pending.2 == applied.2, "{pending:?}");
}

// Each of the two reads waits out the second the fixture gives the files.
#[tokio::test]
async fn files_that_do_not_answer_are_a_late_read_and_not_a_failed_one() {
    let fx = Fixture::waiting("sessions-hang", Duration::from_secs(1));
    let caller = fx.connect(1);
    let one = fx.with_repo(caller).await;
    fx.host.stop_looking().await;
    let stuck = fx.hang.arm(&one.id, 0);
    let late = Arc::clone(&fx.host).directory(one.id.clone(), String::new()).await;
    assert!(matches!(late, Err(Unread::Late)), "{late:?}");
    let late = Arc::clone(&fx.host).workspace(one.id.clone()).await;
    assert!(matches!(late, Err(Unread::Late)));
    drop(stuck);
}

#[tokio::test]
async fn a_checkout_is_read_within_its_wait_or_not_at_all() {
    // The host's own callers wait far longer than a start does for these two values.
    let fx = Fixture::waiting("checkout", Duration::from_secs(60));
    fs::create_dir(fx.repo().join(".git")).unwrap();
    fs::write(fx.repo().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let checkout = || Arc::clone(&fx.host).checkout("one".to_owned(), fx.repo());
    assert_eq!(checkout().await.branch, "main");
    // Every file call of the workspace is taken: the start goes on without it.
    let held: Vec<_> = (0..4).map(|_| fx.host.work.try_hold("one", Lane::Files)).collect();
    assert!(held.iter().all(Option::is_some));
    tokio::time::pause();
    // A start waits seconds at most, whatever the host's other callers wait.
    let late = tokio::time::timeout(Duration::from_secs(5), checkout()).await.unwrap();
    assert!(late.branch.is_empty());
}

/// The baseline of a turn is looked up by name, also for a file that is gone. A path a read
/// refuses is refused here too, and not answered as a file with nothing kept.
#[tokio::test]
async fn a_turn_baseline_of_a_refused_path_is_refused_and_not_none() {
    let fx = Fixture::new("baseline-refused");
    let caller = fx.connect(1);
    let one = fx.with_repo(caller).await;
    // A Fugue directory inside the root, and a link that leaves it.
    fs::create_dir(fx.repo().join("kept")).unwrap();
    symlink(&fx.dir, fx.repo().join("out")).unwrap();
    let ask = |path: &str| {
        let request = pb::ReadTurnBaselineRequest {
            session_id: "s".to_owned(),
            workspace_id: one.id.clone(),
            root_name: "repo".to_owned(),
            path: path.to_owned(),
            ..Default::default()
        };
        Arc::clone(&fx.host).turn_baseline(caller, request)
    };
    for path in ["../x", "out/x", "kept/x"] {
        assert!(ask(path).await.is_err(), "{path}");
    }
    assert_eq!(ask("x").await.unwrap().status, "none");
}
