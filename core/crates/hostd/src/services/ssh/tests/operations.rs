//! Save, Delete and Duplicate over the rows.

use super::*;

#[tokio::test]
async fn every_field_is_checked_before_it_is_stored() {
    let fx = Fixture::new().await;
    let text = str::to_owned;
    let cases: Vec<(Draft, &str)> = vec![
        (Draft { name: text(""), ..draft("x") }, "name must be valid UTF-8 and not empty"),
        (Draft { name: "n".repeat(101), ..draft("x") }, "name must be at most 100 characters"),
        (Draft { name: text("a\u{202e}b"), ..draft("x") }, "name must contain printable characters only"),
        (Draft { name: text(" a"), ..draft("x") }, "name must not start or end with a space"),
        (Draft { host: text(""), ..draft("x") }, "host must be 1..253 characters"),
        (Draft { host: "h".repeat(254), ..draft("x") }, "host must be 1..253 characters"),
        (Draft { host: text("-oProxyCommand=x"), ..draft("x") }, "host must not start with '-'"),
        (Draft { host: text("a b"), ..draft("x") }, "host may contain letters, digits and . - _ : only"),
        (Draft { host: text("$(id)"), ..draft("x") }, "host may contain letters, digits and . - _ : only"),
        (Draft { host: text("a:b"), ..draft("x") }, "host with ':' must be an IPv6 address"),
        (Draft { user: text(""), ..draft("x") }, "user must be valid UTF-8 of 1..128 bytes"),
        (Draft { user: text("-l"), ..draft("x") }, "user must not start with '-'"),
        (Draft { user: text("a b"), ..draft("x") }, "user must not contain spaces or control characters"),
        (Draft { port: 65_536, ..draft("x") }, "port must be between 1 and 65535"),
        (Draft { auth: None, ..draft("x") }, "auth must be KEY_FILE, AGENT or PASSWORD"),
        (Draft { save_mode: None, ..draft("x") }, "save mode must be FOREVER, UNTIL_RESTART or NEVER"),
        (Draft { scope_kind: None, ..draft("x") }, "scope must be global or workspace"),
        (Draft { workspace_id: text("w"), ..draft("x") }, "a global configuration has no workspace id"),
        (in_workspace("x", ""), "a workspace configuration needs a workspace id of at most 128 bytes"),
        (in_workspace("x", "a\nb"), "workspace id must not contain control or format characters"),
        (Draft { auth: Some(Auth::KeyFile), ..draft("x") }, "key path must be valid UTF-8 of at most 4096 bytes"),
        (Draft { auth: Some(Auth::KeyFile), key_path: text("keys/id"), ..draft("x") }, "key path must be absolute or start with ~/"),
        (
            Draft { auth: Some(Auth::KeyFile), key_path: text("/a\u{7}"), ..draft("x") },
            "key path must not contain control or format characters",
        ),
    ];
    for (case, message) in cases {
        refused(fx.save(case).await, Code::SSHInvalidConfig, message);
    }
    let v6 = fx.save(Draft { host: text("::1"), key_path: text("ignored"), ..draft("six") }).await.unwrap();
    assert_eq!((v6.port, v6.key_path.as_str()), (22, ""));
}

#[tokio::test]
async fn names_are_unique_in_a_scope_and_a_scope_does_not_change() {
    let fx = Fixture::new().await;
    let global = fx.save(draft("db")).await.unwrap();
    let taken = "another configuration in this scope already uses this name";
    refused(fx.save(draft("db")).await, Code::SSHNameTaken, taken);
    let own = fx.save(in_workspace("db", WORKSPACE)).await.unwrap();

    let moved = Draft { scope_kind: Some(ScopeKind::Workspace), workspace_id: WORKSPACE.to_owned(), ..edit(&global) };
    refused(fx.save(moved).await, Code::SSHInvalidConfig, "the scope of a configuration cannot change");
    let elsewhere = Draft { workspace_id: "other".to_owned(), ..edit(&own) };
    refused(fx.save(elsewhere).await, Code::SSHNotFound, "ssh configuration not found");
    for workspace in ["", "other"] {
        let read = fx.ssh.get(own.id.clone(), workspace.to_owned()).await;
        refused(read, Code::SSHNotFound, "ssh configuration not found");
        let removed = fx.ssh.delete(own.id.clone(), workspace.to_owned(), true).await;
        refused(removed, Code::SSHNotFound, "ssh configuration not found");
        let copied = fx.ssh.duplicate(own.id.clone(), workspace.to_owned(), String::new()).await;
        refused(copied, Code::SSHNotFound, "ssh configuration not found");
        let Listing::Full(seen) = fx.ssh.list(workspace.to_owned()).await.unwrap() else { panic!("withheld") };
        assert_eq!(seen.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [global.id.as_str()]);
    }
    fx.ssh.get(own.id.clone(), WORKSPACE.to_owned()).await.unwrap();
}

#[tokio::test]
async fn a_jump_is_one_level_deep_and_in_reach() {
    let fx = Fixture::new().await;
    let bastion = fx.save(draft("bastion")).await.unwrap();
    let via = |name: &str, jump: &str| Draft { proxy_jump_id: jump.to_owned(), ..draft(name) };
    let target = fx.save(via("target", &bastion.id)).await.unwrap();
    let own = fx.save(in_workspace("own", WORKSPACE)).await.unwrap();

    let code = Code::SSHInvalidConfig;
    let itself = Draft { proxy_jump_id: bastion.id.clone(), ..edit(&bastion) };
    refused(fx.save(itself).await, code, "a configuration cannot be its own jump");
    let chained = "the jump configuration has its own jump; only one level is allowed";
    refused(fx.save(via("far", &target.id)).await, code, chained);
    let absent = "the jump configuration does not exist in this scope";
    refused(fx.save(via("lost", "unknown")).await, code, absent);
    refused(fx.save(via("peek", &own.id)).await, code, absent);
    let used = Draft { proxy_jump_id: fx.save(draft("second")).await.unwrap().id, ..edit(&bastion) };
    refused(fx.save(used).await, code, "this configuration is used as a jump and cannot have its own jump");
}

#[tokio::test]
async fn a_delete_names_the_users_it_may_and_leaves_no_jump_behind() {
    let fx = Fixture::new().await;
    let bastion = fx.save_with(draft("bastion"), "pw").await.unwrap();
    let via = |draft: Draft| Draft { proxy_jump_id: bastion.id.clone(), ..draft };
    let global = fx.save(via(draft("a global"))).await.unwrap();
    let own = fx.save(via(in_workspace("b own", WORKSPACE))).await.unwrap();
    let other = fx.save(via(in_workspace("c other", "other"))).await.unwrap();
    for (id, name, workspace) in [("c1", "db own", WORKSPACE), ("c2", "db other", "other")] {
        let values = [id, workspace, name, &bastion.id].map(str::to_owned).to_vec();
        let sql = "INSERT INTO database_connections (connection_id, scope_kind, scope_id, name, ssh_config_id, key_id, sealed_body, \
                   created_at, updated_at) VALUES (?, 'workspace', ?, ?, ?, 'v1', x'00', 0, 0)";
        fx.sql(sql, values).await;
    }

    let kept = fx.ssh.delete(bastion.id.clone(), WORKSPACE.to_owned(), false).await.unwrap();
    assert!(!kept.deleted);
    let users: Vec<_> = kept.users.iter().map(|u| (u.kind, u.name.as_str())).collect();
    assert_eq!(users, [("ssh_config", "a global"), ("ssh_config", "b own"), ("database_connection", "db own")]);
    assert_eq!(kept.hidden, 2);
    assert_eq!(fx.records().await.len(), 1);

    let gone = fx.ssh.delete(bastion.id.clone(), WORKSPACE.to_owned(), true).await.unwrap();
    assert!(gone.deleted);
    assert_eq!((gone.users.len(), gone.hidden), (3, 2));
    assert!(fx.records().await.is_empty(), "the secret of a removed configuration stayed");
    for (config, workspace) in [(&global, ""), (&own, WORKSPACE), (&other, "other")] {
        let read = fx.ssh.get(config.id.clone(), workspace.to_owned()).await.unwrap();
        assert_eq!(read.proxy_jump_id, "", "{}", config.name);
    }
}

#[tokio::test]
async fn a_copy_takes_no_secret_and_no_trusted_key() {
    let fx = Fixture::new().await;
    let bastion = fx.save(draft("bastion")).await.unwrap();
    let source = fx.save_with(Draft { proxy_jump_id: bastion.id.clone(), ..draft(&"é".repeat(100)) }, "pw").await.unwrap();
    trust(&fx, &source).await;
    let copy = |name: &str| fx.ssh.duplicate(source.id.clone(), String::new(), name.to_owned());

    let first = copy("").await.unwrap();
    assert_eq!(first.name, format!("{} (copy)", "é".repeat(93)));
    assert_eq!((first.has_secret, first.trusted_host_keys.len(), &first.proxy_jump_id), (false, 0, &bastion.id));
    let second = copy("").await.unwrap();
    assert_eq!(second.name, format!("{} (copy 2)", "é".repeat(91)));
    assert_eq!(copy("mine").await.unwrap().name, "mine");
    let taken = "another configuration in this scope already uses this name";
    refused(copy("mine").await, Code::SSHNameTaken, taken);
    refused(copy(" x").await, Code::SSHInvalidConfig, "name must not start or end with a space");
    assert_eq!(fx.records().await.len(), 1);
    let read = fx.ssh.get(first.id.clone(), String::new()).await.unwrap();
    assert!(!read.has_secret && read.trusted_host_keys.is_empty());
}

/// Stores a host key the owner has accepted, as part 2's `TrustHostKey` will.
async fn trust(fx: &Fixture, config: &Config) {
    let (vault, id) = (fx.vault.clone(), config.id.clone());
    fx.store
        .call(move |conn| {
            let (mut config, mut body) = super::super::store::load_visible(conn, &id, "")?.open(&vault)?;
            body.trusted_host_keys = vec!["ssh-ed25519 AAAA".to_owned()];
            config.trusted_host_keys = body.trusted_host_keys.clone();
            super::super::store::update(conn, &vault, &config, &body)
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_trusted_key_stays_only_with_its_address() {
    let fx = Fixture::new().await;
    let saved = fx.save(draft("db")).await.unwrap();
    trust(&fx, &saved).await;
    let renamed = fx.save(Draft { name: "db 2".to_owned(), user: "other".to_owned(), ..edit(&saved) }).await.unwrap();
    assert_eq!(renamed.trusted_host_keys, ["ssh-ed25519 AAAA"]);
    let moved = fx.save(Draft { port: 2222, ..edit(&renamed) }).await.unwrap();
    assert!(moved.trusted_host_keys.is_empty());
}

#[tokio::test]
async fn a_row_edited_in_the_database_does_not_open() {
    let fx = Fixture::new().await;
    let bastion = fx.save(draft("bastion")).await.unwrap();
    let target = fx.save(draft("target")).await.unwrap();
    let other = fx.save(draft("other")).await.unwrap();

    fx.sql("UPDATE ssh_configs SET proxy_jump_id = ? WHERE config_id = ?", vec![bastion.id.clone(), target.id.clone()]).await;
    let read = fx.ssh.get(target.id.clone(), String::new()).await;
    refused(read, Code::Internal, "internal error");
    // A row moved into a workspace no longer matches what was sealed.
    fx.sql("UPDATE ssh_configs SET scope_kind = 'workspace', scope_id = 'w' WHERE config_id = ?", vec![other.id.clone()]).await;
    assert!(fx.ssh.get(other.id.clone(), "w".to_owned()).await.is_err());
}
