//! A workspace whose file system does not answer holds up itself only.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::super::work::Lane;
use super::gate::ANY;
use super::*;

const SILENT: &str = "the files of the workspace did not answer in time";

fn read(workspace: &pb::Workspace, path: &str) -> pb::ReadWorkspaceFileRequest {
    pb::ReadWorkspaceFileRequest {
        workspace_id: workspace.id.clone(),
        root_name: "repo".to_owned(),
        path: path.to_owned(),
        ..Default::default()
    }
}

fn open(workspaces: &[&pb::Workspace]) -> pb::SetOpenFilesRequest {
    let files = workspaces
        .iter()
        .map(|ws| pb::OpenFile { workspace_id: ws.id.clone(), root_name: "repo".to_owned(), path: "f".to_owned(), ..Default::default() })
        .collect();
    pb::SetOpenFilesRequest { window_id: "w1".to_owned(), files, ..Default::default() }
}

impl Fixture {
    /// Two workspaces, each with a root that holds `f`.
    async fn two(&self, caller: Caller) -> (pb::Workspace, pb::Workspace) {
        let one = self.with_repo(caller).await;
        let other = self.dir.join("other");
        fs::create_dir(&other).unwrap();
        fs::write(self.repo().join("f"), "1").unwrap();
        fs::write(other.join("f"), "2").unwrap();
        let second = self.create(caller).await;
        let two = self.add_root(caller, &second, "repo", other).await.unwrap();
        (one, two)
    }

    async fn store_answers(&self) {
        tokio::time::timeout(BOUND, self.store.call(|_| Ok(()))).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn a_workspace_that_hangs_holds_up_no_other() {
    let fx = Fixture::waiting("hang", Duration::from_secs(3));
    let caller = fx.connect(1);
    let (one, two) = fx.two(caller).await;
    let mut stuck = fx.hang.arm(&one.id, 0);
    let first = tokio::spawn(Arc::clone(&fx.host).get(caller, pb::GetWorkspaceRequest { id: one.id.clone(), ..Default::default() }));
    stuck.reached().await;

    // The database and the other workspace answer.
    fx.store_answers().await;
    let content = Arc::clone(&fx.host).read_file(caller, read(&two, "f")).await.unwrap().content;
    assert_eq!(content, "2");
    // The list gives the one that hangs as it was last seen.
    let listed = Arc::clone(&fx.host).list(caller, Default::default()).await.unwrap();
    assert_eq!(listed.workspaces.iter().map(|ws| ws.id.clone()).collect::<Vec<_>>(), [one.id.clone(), two.id.clone()]);
    // A set is taken without the files of the one that hangs.
    assert_eq!(Arc::clone(&fx.host).set_open_files(caller, open(&[&one, &two])).await.unwrap().watched, 1);
    // Its own callers are told in time.
    assert_eq!(fx.get(caller, &one.id).await.unwrap_err().message(), SILENT);
    assert_eq!(first.await.unwrap().unwrap_err().message(), SILENT);

    drop(stuck);
    assert!(fx.get(caller, &one.id).await.is_ok());
}

#[tokio::test]
async fn a_delete_is_announced_before_its_trees_are_removed_and_holds_up_no_other() {
    let fx = Fixture::new("delete-hang");
    let caller = fx.connect(1);
    let (one, two) = fx.two(caller).await;
    let mut events = fx.subscribe(WORKSPACES).await;
    let request = pb::DeleteWorkspaceRequest {
        id: one.id.clone(),
        expected_hash: one.config_hash.clone(),
        confirm_name: "w".to_owned(),
        ..Default::default()
    };
    // The third touch is the removal of the trees: two loads come before it.
    let mut stuck = fx.hang.arm(&one.id, 2);
    let delete = tokio::spawn(Arc::clone(&fx.host).delete(caller, request));
    stuck.reached().await;

    let (kind, summary) = next(&mut events).await;
    assert_eq!((kind, &summary["id"]), ("deleted", &serde_json::json!(one.id)));
    assert_eq!(fx.host.ids().await.unwrap(), std::slice::from_ref(&two.id));
    assert!(fx.config_path(&one.id).exists());
    assert_eq!(Arc::clone(&fx.host).read_file(caller, read(&two, "f")).await.unwrap().content, "2");

    drop(stuck);
    delete.await.unwrap().unwrap();
    assert!(!fx.config_path(&one.id).exists());
    assert!(fx.host.watch.seen(&one.id).is_none());
}

#[tokio::test]
async fn one_workspace_cannot_take_the_threads_of_the_others() {
    let fx = Fixture::new("lanes");
    let work = &fx.host.work;
    let all_of = |id: &str| {
        let lanes = [Lane::Change, Lane::Search, Lane::Look, Lane::Files, Lane::Files, Lane::Files, Lane::Files];
        lanes.iter().map(|lane| work.try_hold(id, *lane)).collect::<Vec<_>>()
    };
    let one = all_of("one");
    assert!(one.iter().all(Option::is_some));
    assert!(work.try_hold("one", Lane::Files).is_none() && work.try_hold("one", Lane::Change).is_none());
    // Another still has every lane.
    let two = all_of("two");
    assert!(two.iter().all(Option::is_some));
    // The threads are bounded all together.
    let rest: Vec<_> = (0..40).filter_map(|at| work.try_hold(&at.to_string(), Lane::Change)).collect();
    assert_eq!(one.len() + two.len() + rest.len(), 32);
}

#[tokio::test]
async fn a_search_has_a_lane_of_its_own_and_one_nobody_waits_for_keeps_nothing() {
    let fx = Fixture::new("search");
    let caller = fx.connect(1);
    let (one, two) = fx.two(caller).await;
    let find = |ws: &pb::Workspace, query: &str| {
        let request = pb::FindWorkspaceFilesRequest { workspace_id: ws.id.clone(), query: query.to_owned(), ..Default::default() };
        Arc::clone(&fx.host).find_files(caller, request)
    };
    // Every file call of the workspace is taken: a search does not wait for one.
    let files: Vec<_> = (0..4).map(|_| fx.host.work.try_hold(&one.id, Lane::Files)).collect();
    assert_eq!(tokio::time::timeout(BOUND, find(&one, "f")).await.unwrap().unwrap().files.len(), 1);
    drop(files);
    fx.host.watch.index.clear();

    // The first touch loads the workspace, the second is the search's.
    let mut stuck = fx.hang.arm(&one.id, 1);
    let search = tokio::spawn(find(&one, ""));
    stuck.reached().await;
    assert_eq!(Arc::clone(&fx.host).read_file(caller, read(&one, "f")).await.unwrap().content, "1");
    assert_eq!(find(&two, "f").await.unwrap().files.len(), 1);
    search.abort();
    assert!(search.await.unwrap_err().is_cancelled());
    drop(stuck);

    fx.host.work.run(&one.id, Lane::Search, BOUND, || ()).await.unwrap();
    fs::write(fx.repo().join("late"), "1").unwrap();
    assert_eq!(find(&one, "late").await.unwrap().files.len(), 1);
}

#[tokio::test]
async fn a_save_waits_for_a_place_on_the_storage_thread() {
    let fx = Fixture::new("queue");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "0").unwrap();
    let request = pb::WriteWorkspaceFileRequest {
        command_id: "c1".to_owned(),
        workspace_id: workspace.id.clone(),
        root_name: "repo".to_owned(),
        path: "a".to_owned(),
        base_version: hash(b"0"),
        content: "1".to_owned(),
        ..Default::default()
    };
    let (release, released) = mpsc::channel::<()>();
    let mut holder = Box::pin(fx.store.call(move |_| {
        let _released = released.recv();
        Ok(())
    }));
    assert!(futures::poll!(&mut holder).is_pending());
    // The rest of the 64 places.
    let mut queued: Vec<_> = (0..63).map(|_| Box::pin(fx.store.call(|_| Ok(())))).collect();
    for call in &mut queued {
        assert!(futures::poll!(call).is_pending());
    }
    let mut save = tokio::spawn(Arc::clone(&fx.host).write_file(caller, request));
    // Waits for the places, where a refusal would end it at once.
    assert!(tokio::time::timeout(Duration::from_millis(500), &mut save).await.is_err());

    drop(release);
    holder.await.unwrap();
    futures::future::join_all(queued).await;
    save.await.unwrap().unwrap();
    assert_eq!(fs::read_to_string(fx.repo().join("a")).unwrap(), "1");
}

#[tokio::test]
async fn a_host_that_stops_waits_for_a_change_that_runs() {
    let fx = Fixture::new("close");
    let caller = fx.connect(1);
    let created = fx.create(caller).await;
    let text = fs::read_to_string(fx.config_path(&created.id)).unwrap();
    let mut stuck = fx.hang.arm(&created.id, 0);
    let update = tokio::spawn(fx.update(caller, &created, &format!("{text}\n[policy]\napproval_mode = \"ask\"\n")));
    stuck.reached().await;
    let host = Arc::clone(&fx.host);
    let mut close = tokio::spawn(async move { host.close(BOUND).await });
    assert!(tokio::time::timeout(Duration::from_millis(500), &mut close).await.is_err());

    drop(stuck);
    close.await.unwrap().unwrap();
    update.await.unwrap().unwrap();
    // The files and the record agree, and no other change starts.
    let (model, id) = (Arc::clone(&fx.host.model), created.id.clone());
    let kept = fx.store.call(move |db| Ok(model.get(db, &id).map(|ws| ws.config.policy.approval_mode))).await.unwrap();
    assert_eq!(kept.unwrap(), "ask");
    assert_eq!(fx.get(caller, &created.id).await.unwrap_err().message(), "internal error");
}

#[tokio::test]
async fn files_of_a_workspace_that_hangs_are_left_out_of_a_set_and_no_other_is() {
    let fx = Fixture::waiting("plan-hang", Duration::from_secs(3));
    let caller = fx.connect(1);
    let (one, two) = fx.two(caller).await;
    // The second workspace loads, and then its files do not answer.
    let mut stuck = fx.hang.arm(&two.id, 1);
    let set = tokio::spawn(Arc::clone(&fx.host).set_open_files(caller, open(&[&one, &two])));
    stuck.reached().await;
    // It holds no place among the file calls of the first.
    let free = || {
        // Held together, so that each takes another place.
        let held: [_; 4] = std::array::from_fn(|_| fx.host.work.try_hold(&one.id, Lane::Files));
        held.iter().flatten().count()
    };
    let all_free = async {
        while free() < 4 {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), all_free).await.unwrap();
    assert_eq!(set.await.unwrap().unwrap().watched, 1);
}

#[tokio::test]
async fn a_set_sent_again_keeps_what_was_watched_of_a_workspace_that_hangs() {
    let fx = Fixture::waiting("kept", Duration::from_secs(3));
    let caller = fx.connect(1);
    let (one, two) = fx.two(caller).await;
    // No look runs, so that only the calls below touch the files.
    fx.host.stop_looking().await;
    fs::write(fx.dir.join("other/g"), "3").unwrap();
    let send = |request| Arc::clone(&fx.host).set_open_files(caller, request);
    assert_eq!(send(open(&[&one, &two])).await.unwrap().watched, 2);
    let mut new = open(&[&two]).files.remove(0);
    new.path = "g".to_owned();

    // Its configuration does not answer, and then its files.
    for pass in [0, 1] {
        let mut request = open(&[&one, &two]);
        request.files.push(new.clone());
        let mut stuck = fx.hang.arm(&two.id, pass);
        let sent = tokio::spawn(send(request));
        stuck.reached().await;
        // The file that is new is left out, and the one that was watched stays.
        assert_eq!(sent.await.unwrap().unwrap().watched, 2, "{pass}");
        drop(stuck);
        fx.host.work.run(&two.id, Lane::Change, BOUND, || ()).await.unwrap();
    }

    // One that the window closed goes, whether its workspace answers or not.
    let mut request = open(&[&one]);
    request.files.push(new);
    let mut stuck = fx.hang.arm(&two.id, 0);
    let sent = tokio::spawn(send(request));
    stuck.reached().await;
    assert_eq!(sent.await.unwrap().unwrap().watched, 1);
}

#[tokio::test]
async fn a_new_workspace_is_announced_before_anything_done_to_it() {
    let fx = Fixture::new("create-delete");
    let caller = fx.connect(1);
    let mut events = fx.subscribe(WORKSPACES).await;
    // The second touch is the load of the workspace once it is recorded.
    let mut stuck = fx.hang.arm(ANY, 1);
    let request = pb::CreateWorkspaceRequest { name: "w".to_owned(), ..Default::default() };
    let create = tokio::spawn(Arc::clone(&fx.host).create(caller, request));
    stuck.reached().await;

    let id = fx.host.ids().await.unwrap().remove(0);
    let request = pb::DeleteWorkspaceRequest {
        id: id.clone(),
        expected_hash: hash(&fs::read(fx.config_path(&id)).unwrap()),
        confirm_name: "w".to_owned(),
        ..Default::default()
    };
    let mut delete = tokio::spawn(Arc::clone(&fx.host).delete(caller, request));
    // It waits: there is nothing yet that it could be announced after.
    assert!(tokio::time::timeout(Duration::from_millis(500), &mut delete).await.is_err());

    drop(stuck);
    create.await.unwrap().unwrap();
    delete.await.unwrap().unwrap();
    for kind in ["created", "deleted"] {
        let (heard, summary) = next(&mut events).await;
        assert_eq!((heard, &summary["id"]), (kind, &serde_json::json!(id)));
    }
}

#[tokio::test]
async fn a_change_that_is_stored_is_announced_though_its_call_fails() {
    let fx = Fixture::new("stored");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let dir = fx.config_path(&workspace.id).parent().unwrap().to_owned();
    let mut events = fx.subscribe(WORKSPACES).await;
    let patch: pb::ConfigPatch = serde_json::from_value(serde_json::json!({
        "dottedKey": "policy.approval_mode", "op": "CONFIG_PATCH_OP_SET", "value": "ask"
    }))
    .unwrap();
    let request = pb::PatchWorkspaceConfigRequest {
        command_id: "c1".to_owned(),
        workspace_id: workspace.id.clone(),
        expected_hash: workspace.config_hash.clone(),
        patches: vec![patch],
        ..Default::default()
    };

    // WORKSPACE.md, written last, cannot be.
    fx.hang.seal(dir.clone());
    assert!(Arc::clone(&fx.host).patch(caller, request.clone()).await.is_err());
    let (kind, summary) = next(&mut events).await;
    assert_eq!(kind, "config_changed");
    // A later change, which the retry of the first does not answer with.
    let written = fs::read(fx.config_path(&workspace.id)).unwrap();
    fs::write(fx.config_path(&workspace.id), [written.as_slice(), b"# later\n"].concat()).unwrap();
    // The retry answers with the change, where its old hash would be refused.
    let patched = Arc::clone(&fx.host).patch(caller, request).await.unwrap().workspace.as_option().unwrap().clone();
    assert_eq!(serde_json::json!(patched.config_revision), summary["config_revision"]);
    assert_ne!(patched.config_hash, workspace.config_hash);
    assert_eq!(patched.raw_toml, written);
    fs::write(fx.config_path(&workspace.id), &written).unwrap();

    // A change that is not a command, which the other changes of roots and confirmations share.
    fx.hang.seal(dir.clone());
    let request = pb::RemoveRootRequest {
        id: workspace.id.clone(),
        name: "repo".to_owned(),
        expected_hash: patched.config_hash.clone(),
        ..Default::default()
    };
    assert!(Arc::clone(&fx.host).remove_root(caller, request).await.is_err());
    assert_eq!(next(&mut events).await.0, "root_removed");
    assert!(fx.host.watch.seen(&workspace.id).unwrap().roots.is_empty());
    // Or the fixture cannot remove what is in it.
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
}

#[tokio::test]
async fn a_creation_and_a_rejection_that_cannot_be_read_back_are_announced() {
    let fx = Fixture::new("read-back");
    let caller = fx.connect(1);
    let mut events = fx.subscribe(WORKSPACES).await;
    // The second touch is the load after the record is saved.
    let mut stuck = fx.hang.arm(ANY, 1);
    let request = pb::CreateWorkspaceRequest { name: "w".to_owned(), ..Default::default() };
    let create = tokio::spawn(Arc::clone(&fx.host).create(caller, request));
    stuck.reached().await;
    let id = fx.host.ids().await.unwrap().remove(0);
    let file = fx.config_path(&id);
    let text = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    drop(stuck);
    assert!(create.await.unwrap().is_err());
    let (kind, summary) = next(&mut events).await;
    assert_eq!((kind, &summary["id"], &summary["name"]), ("created", &serde_json::json!(id), &serde_json::json!("w")));

    fs::write(&file, [text.as_slice(), b"[policy]\napproval_mode = \"ask\"\n"].concat()).unwrap();
    let pending = fx.get(caller, &id).await.unwrap();
    assert!(pending.pending_policy_confirmation);
    let request = pb::RejectWorkspaceConfigRequest { id: id.clone(), expected_hash: pending.config_hash, ..Default::default() };
    let mut stuck = fx.hang.arm(&id, 1);
    let reject = tokio::spawn(Arc::clone(&fx.host).reject(caller, request));
    stuck.reached().await;
    fs::remove_file(&file).unwrap();
    drop(stuck);
    assert!(reject.await.unwrap().is_err());
    // After what the read of the pending file announced, if anything.
    loop {
        let (kind, summary) = next(&mut events).await;
        if kind == "rejected" {
            assert_eq!(summary["pending_policy_confirmation"], false);
            break;
        }
    }
}
