use super::*;

#[test]
fn the_runtime_has_a_fixed_number_of_workers() {
    assert_eq!(build_runtime().unwrap().metrics().num_workers(), WORKER_THREADS);
}

#[test]
fn a_host_that_cannot_open_the_transcripts_is_never_announced() {
    use std::os::unix::fs::DirBuilderExt;
    let dir = std::env::temp_dir().join(format!("fugue-hostd-unannounced-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let runtime = build_runtime().unwrap();
    runtime.block_on(async {
        let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
        let store = Store::open(&dir, &SystemClock, &ids).unwrap();
        store
            .call(|conn| {
                conn.execute("ALTER TABLE vendor_sessions RENAME TO vendor_sessions_gone", [])
                    .map_err(|err| fugue_storage::db_error("break the sessions table", err))
            })
            .await
            .unwrap();
        store.close(CLOSE_DEADLINE).await.unwrap();
    });
    let data_dir = dir.to_str().unwrap().to_owned();
    let cfg = Config::from_env(|key| (key == config::ENV_DATA_DIR).then(|| data_dir.clone().into())).unwrap();

    let refused = runtime.block_on(run_daemon(cfg, false)).unwrap_err();

    assert!(refused.contains("open the transcripts"), "{refused}");
    assert!(!dir.join("host.json").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_exit_does_not_wait_for_a_blocking_task() {
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let (ended, end) = std::sync::mpsc::channel();
    run_to_exit(build_runtime().unwrap(), async move {
        let (entered, running) = tokio::sync::oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let _ = entered.send(());
            // Held until the test releases it; the bound only ends a run that waits for it.
            let released = blocked.recv_timeout(Duration::from_secs(30)).is_ok();
            let _ = ended.send(released);
        });
        running.await.unwrap();
    });
    release.send(()).unwrap();
    assert!(end.recv().unwrap(), "the exit waited for the blocking task");
}
