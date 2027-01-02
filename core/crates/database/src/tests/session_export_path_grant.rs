//! Path confinement, grant lifecycle, overwrite, and mid-export file-appearance tests.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{draft, Fixture};
use crate::{
    Auth, Draft, ExportFormat, ExportGrantInput, ExportInput, SaveInput, SaveMode, SslChoice, SslMode, EXPORT_GRANT_TTL, MAX_EXPORT_GRANTS,
    MAX_PATH_BYTES,
};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER_A: &str = "conn-a";
const OWNER_B: &str = "conn-b";

fn pg_draft(name: &str, port: u16) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.database = "shop".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fugue-export-pg-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn no_temp_files(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with(".fugue-export-"), "temp file left behind: {name}");
    }
}

async fn setup_session(cfg: ExtConfig) -> (Fixture, FakePgExt, String) {
    let f = Fixture::locked(None);
    f.unlock().await;
    let pg = FakePgExt::start(cfg).await;
    let conn = f.db.save(SaveInput { draft: pg_draft("exp", pg.addr.port()), ..Default::default() }).await.unwrap();
    let sess = tokio::time::timeout(TEST_TIMEOUT, f.db.open_session(&conn.id, "", "")).await.unwrap().unwrap();
    (f, pg, sess.session_id)
}

fn simple_rows_cfg() -> ExtConfig {
    ExtConfig::new(|_| ExtAction::Rows {
        cols: vec![ExtCol { name: "id".to_owned(), oid: 23 }, ExtCol { name: "note".to_owned(), oid: 25 }],
        rows: vec![vec![Some(b"1".to_vec()), Some(b"ok".to_vec())]],
        notices: Vec::new(),
        tag: "SELECT 1".to_owned(),
    })
}

fn grant_req(sess: &str, owner: &str, path: &Path, overwrite_allowed: bool) -> ExportGrantInput {
    ExportGrantInput {
        session_id: sess.to_owned(),
        workspace_id: String::new(),
        owner: owner.to_owned(),
        path: path.to_string_lossy().into_owned(),
        overwrite_allowed,
    }
}

fn export_req(sess: &str, owner: &str, token: &str, sql: &str, overwrite: bool) -> ExportInput {
    ExportInput {
        session_id: sess.to_owned(),
        workspace_id: String::new(),
        sql: sql.to_owned(),
        format: ExportFormat::Csv,
        grant_token: token.to_owned(),
        owner: owner.to_owned(),
        overwrite,
        omit_header: false,
        schema: String::new(),
        table: String::new(),
    }
}

#[tokio::test]
async fn path_confinement_refuses_and_accepts_expected_paths() {
    let (f, _pg, sess) = setup_session(simple_rows_cfg()).await;
    let dir = temp_dir("paths");
    let outside = temp_dir("outside");
    let victim = outside.join("victim.txt");
    let inner = dir.join("inner.csv");
    let subdir = dir.join("sub");
    std::fs::write(&victim, "keep").unwrap();
    std::fs::write(&inner, "inner").unwrap();
    std::fs::create_dir(&subdir).unwrap();
    symlink(&victim, dir.join("escape.csv")).unwrap();
    symlink(&outside, dir.join("dirlink.csv")).unwrap();
    symlink(&inner, dir.join("inside.csv")).unwrap();
    symlink(dir.join("missing"), dir.join("dangling.csv")).unwrap();
    let fifo = dir.join("pipe.csv");
    assert!(rustix::fs::mknodat(rustix::fs::CWD, &fifo, rustix::fs::FileType::Fifo, rustix::fs::Mode::from_raw_mode(0o600), 0).is_ok());
    let sock = dir.join("sock.csv");
    let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();

    let too_long = format!("/{}", "a".repeat(MAX_PATH_BYTES));
    let unclean = format!("{}/../{}/x.csv", dir.display(), dir.file_name().unwrap().to_string_lossy());
    let refused = vec![
        String::new(),
        "relative.csv".to_owned(),
        unclean,
        format!("{}/x.csv/", dir.display()),
        format!("{}//x.csv", dir.display()),
        format!("{}/x\0.csv", dir.display()),
        too_long,
        "/".to_owned(),
        "/dev/null".to_owned(),
        dir.join("missing").join("x.csv").to_string_lossy().into_owned(),
        subdir.to_string_lossy().into_owned(),
        dir.join("escape.csv").to_string_lossy().into_owned(),
        dir.join("dirlink.csv").to_string_lossy().into_owned(),
        dir.join("dangling.csv").to_string_lossy().into_owned(),
        fifo.to_string_lossy().into_owned(),
        sock.to_string_lossy().into_owned(),
    ];
    for bad in refused {
        let req = ExportGrantInput {
            session_id: sess.clone(),
            workspace_id: String::new(),
            owner: OWNER_A.to_owned(),
            path: bad.clone(),
            overwrite_allowed: true,
        };
        let err = f.db.register_export_grant(req).await.unwrap_err();
        assert_eq!(err.code(), Code::DatabaseExportPathInvalid, "path {bad:?}: {err:?}");
    }
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");

    // Accepted: inside symlink replaced without modifying target.
    let inside_link = dir.join("inside.csv");
    let g = f.db.register_export_grant(grant_req(&sess, OWNER_A, &inside_link, true)).await.unwrap();
    assert!(g.exists);
    let out = tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(export_req(&sess, OWNER_A, &g.token, "SELECT 1", true)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out.rows, 1);
    assert_eq!(std::fs::read_to_string(&inner).unwrap(), "inner");
    assert_eq!(std::fs::read_to_string(&inside_link).unwrap(), "id,note\n1,ok\n");
    no_temp_files(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&outside);
}

#[tokio::test]
async fn grant_owner_session_workspace_expiry_single_use_bounds_and_lock() {
    let (f, _pg, sess) = setup_session(simple_rows_cfg()).await;
    let dir = temp_dir("grants");
    let out_path = dir.join("g.csv");
    let g = f.db.register_export_grant(grant_req(&sess, OWNER_A, &out_path, false)).await.unwrap();
    assert_eq!(g.token.len(), 64);
    assert!(!g.exists);
    assert_eq!(f.db.grants.live_count(), 1);

    // Foreign owner, session, and workspace fail with the same error and do not spend the grant.
    assert_eq!(
        f.db.export_result(export_req(&sess, OWNER_B, &g.token, "SELECT 1", false)).await.unwrap_err().code(),
        Code::DatabaseExportGrantInvalid
    );
    let mut bad_ws = export_req(&sess, OWNER_A, &g.token, "SELECT 1", false);
    bad_ws.workspace_id = "other-ws".to_owned();
    assert_eq!(f.db.export_result(bad_ws).await.unwrap_err().code(), Code::DatabaseSessionNotFound);
    assert_eq!(
        f.db.grants.take_matching(&g.token, OWNER_A, "other-sess", "", f.clock_now()).err().unwrap().code(),
        Code::DatabaseExportGrantInvalid
    );
    assert_eq!(
        f.db.grants.take_matching(&g.token, OWNER_A, &sess, "other-ws", f.clock_now()).err().unwrap().code(),
        Code::DatabaseExportGrantInvalid
    );
    assert_eq!(f.db.grants.live_count(), 1);

    // Valid spend works once.
    let res = tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(export_req(&sess, OWNER_A, &g.token, "SELECT 1", false)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(res.rows, 1);
    assert_eq!(std::fs::read_to_string(&out_path).unwrap(), "id,note\n1,ok\n");
    std::fs::remove_file(&out_path).unwrap();
    assert_eq!(
        f.db.export_result(export_req(&sess, OWNER_A, &g.token, "SELECT 1", false)).await.unwrap_err().code(),
        Code::DatabaseExportGrantInvalid
    );

    // Expiry removes the grant.
    let g_exp = f.db.register_export_grant(grant_req(&sess, OWNER_A, &out_path, false)).await.unwrap();
    f.clock.advance(EXPORT_GRANT_TTL);
    assert_eq!(
        f.db.export_result(export_req(&sess, OWNER_A, &g_exp.token, "SELECT 1", false)).await.unwrap_err().code(),
        Code::DatabaseExportGrantInvalid
    );
    assert_eq!(f.db.grants.live_count(), 0);

    // Bound of 64 live grants.
    for _ in 0..MAX_EXPORT_GRANTS {
        let _ = f.db.register_export_grant(grant_req(&sess, OWNER_A, &out_path, false)).await.unwrap();
    }
    assert_eq!(f.db.register_export_grant(grant_req(&sess, OWNER_A, &out_path, false)).await.unwrap_err().code(), Code::FailedPrecondition);

    // Vault lock drops every live grant.
    f.vault.lock();
    assert_eq!(f.db.grants.live_count(), 0);
    no_temp_files(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn overwrite_and_file_appearing_mid_export_preserve_existing_file() {
    let dir = temp_dir("overwrite");
    let path = dir.join("existing.csv");
    std::fs::write(&path, "mine").unwrap();
    let (f, _pg, sess) = setup_session(simple_rows_cfg()).await;

    // Without overwrite, refusal spends the grant and preserves the file.
    let g1 = f.db.register_export_grant(grant_req(&sess, OWNER_A, &path, false)).await.unwrap();
    assert!(g1.exists);
    assert_eq!(
        f.db.export_result(export_req(&sess, OWNER_A, &g1.token, "SELECT 1", false)).await.unwrap_err().code(),
        Code::DatabaseExportExists
    );
    assert_eq!(
        f.db.export_result(export_req(&sess, OWNER_A, &g1.token, "SELECT 1", false)).await.unwrap_err().code(),
        Code::DatabaseExportGrantInvalid
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");

    // Request overwrite=true without grant overwrite_allowed is refused.
    let g2 = f.db.register_export_grant(grant_req(&sess, OWNER_A, &path, false)).await.unwrap();
    assert_eq!(
        f.db.export_result(export_req(&sess, OWNER_A, &g2.token, "SELECT 1", true)).await.unwrap_err().code(),
        Code::DatabaseExportExists
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");

    // Overwrite succeeds when both flags are set.
    let g3 = f.db.register_export_grant(grant_req(&sess, OWNER_A, &path, true)).await.unwrap();
    let _ = tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(export_req(&sess, OWNER_A, &g3.token, "SELECT 1", true)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "id,note\n1,ok\n");

    // File appearing mid-export survives linkat (no-overwrite).
    let race_path = dir.join("race.csv");
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let mut cfg = simple_rows_cfg();
    cfg.faults.pause_before_execute = Some((1, Arc::clone(&paused), Arc::clone(&release)));
    let (f2, _pg2, sess2) = setup_session(cfg).await;
    let g4 = f2.db.register_export_grant(grant_req(&sess2, OWNER_A, &race_path, false)).await.unwrap();
    let db = Arc::clone(&f2.db);
    let task = tokio::spawn(async move { db.export_result(export_req(&sess2, OWNER_A, &g4.token, "SELECT 1", false)).await });
    tokio::time::timeout(TEST_TIMEOUT, paused.notified()).await.unwrap();
    std::fs::write(&race_path, "arrived-late").unwrap();
    release.notify_one();
    let err = tokio::time::timeout(TEST_TIMEOUT, task).await.unwrap().unwrap().unwrap_err();
    assert_eq!(err.code(), Code::DatabaseExportExists);
    assert_eq!(std::fs::read_to_string(&race_path).unwrap(), "arrived-late");
    no_temp_files(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}
