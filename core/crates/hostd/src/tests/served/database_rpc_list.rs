//! Direct and SSH-tunnelled `ListDatabases` tests over the served router.

use std::net::SocketAddr;

use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::ssh::v1 as sshpb;
use fugue_rpc::CallError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{started, DEADLINE};
use crate::services::ssh::tests::server::{Fake, Options};

const USER: &str = "deploy";
const PASSWORD: &str = "remote-password";

struct TinyPg {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for TinyPg {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_pg_frame(s: &mut tokio::net::TcpStream, tag: u8, body: &[u8]) {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

async fn send_row(s: &mut tokio::net::TcpStream, val: &str) {
    let mut row = Vec::with_capacity(6 + val.len());
    row.extend_from_slice(&1i16.to_be_bytes());
    row.extend_from_slice(&i32::try_from(val.len()).unwrap().to_be_bytes());
    row.extend_from_slice(val.as_bytes());
    write_pg_frame(s, b'D', &row).await;
}

impl TinyPg {
    async fn start(names: &'static [&'static str], query_err: Option<&'static str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut hdr = [0u8; 8];
                    if s.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                    if len > 8 {
                        let mut rest = vec![0u8; len - 8];
                        let _ = s.read_exact(&mut rest).await;
                    }
                    write_pg_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                    write_pg_frame(&mut s, b'Z', b"I").await;
                    loop {
                        let mut qhdr = [0u8; 5];
                        if s.read_exact(&mut qhdr).await.is_err() {
                            return;
                        }
                        let qlen = u32::from_be_bytes([qhdr[1], qhdr[2], qhdr[3], qhdr[4]]) as usize;
                        let mut qbody = vec![0u8; qlen.saturating_sub(4)];
                        if !qbody.is_empty() && s.read_exact(&mut qbody).await.is_err() {
                            return;
                        }
                        if qhdr[0] == b'X' {
                            return;
                        }
                        if let Some(msg) = query_err {
                            let mut err = b"C42501\0M".to_vec();
                            err.extend_from_slice(msg.as_bytes());
                            err.extend_from_slice(b"\0\0");
                            write_pg_frame(&mut s, b'E', &err).await;
                            write_pg_frame(&mut s, b'Z', b"I").await;
                        } else {
                            for name in names {
                                send_row(&mut s, name).await;
                            }
                            write_pg_frame(&mut s, b'C', b"SELECT\0").await;
                            write_pg_frame(&mut s, b'Z', b"I").await;
                        }
                    }
                });
            }
        });
        Self { addr, task }
    }
}

fn db_conn(name: &str, port: u16, ssh_config_id: String) -> pb::DbConnection {
    pb::DbConnection {
        name: name.to_owned(),
        engine: pb::DbEngine::DB_ENGINE_POSTGRES.into(),
        host: "127.0.0.1".to_owned(),
        port: u32::from(port),
        user: "app".to_owned(),
        env_label: "dev".to_owned(),
        auth: pb::DbAuth::DB_AUTH_NONE.into(),
        save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
        scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
        ssh_config_id,
        ssl: pb::DbSsl { mode: pb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }.into(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn list_databases_direct_tunneled_and_fixed_error_text() {
    let (host, app) = started().await;
    let pg = TinyPg::start(&["app", "postgres"], None).await;

    let saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            pb::SaveConnectionRequest { connection: db_conn("direct-list", pg.addr.port(), String::new()).into(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let direct_id = saved.connection.into_option().unwrap().id;
    let listed: pb::ListDatabasesResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ListDatabases",
            pb::ListDatabasesRequest { id: direct_id, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(listed.databases, vec!["app", "postgres"]);

    // Tunnelled ListDatabases over SSH.
    let server = Fake::start(Options::default()).await;
    let ssh_cfg = sshpb::SshConfig {
        name: "list-bastion".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: u32::from(server.port),
        user: USER.to_owned(),
        auth: sshpb::SshAuth::SSH_AUTH_PASSWORD.into(),
        save_mode: sshpb::SshSaveMode::SSH_SAVE_MODE_FOREVER.into(),
        scope_kind: sshpb::SshScopeKind::SSH_SCOPE_KIND_GLOBAL.into(),
        ..Default::default()
    };
    let saved_ssh: sshpb::SaveResponse = app
        .0
        .unary(
            "/fugue.ssh.v1.SshConfigService/Save",
            sshpb::SaveRequest { config: ssh_cfg.into(), secret: PASSWORD.as_bytes().to_vec(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let ssh_id = saved_ssh.config.into_option().unwrap().id;
    let _: sshpb::TrustHostKeyResponse = app
        .0
        .unary(
            "/fugue.ssh.v1.SshConfigService/TrustHostKey",
            sshpb::TrustHostKeyRequest { id: ssh_id.clone(), fingerprint: server.fingerprint(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let tun_saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            pb::SaveConnectionRequest { connection: db_conn("tunnel-list", pg.addr.port(), ssh_id).into(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let tun_id = tun_saved.connection.into_option().unwrap().id;
    let tun_listed: pb::ListDatabasesResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ListDatabases",
            pb::ListDatabasesRequest { id: tun_id, ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(tun_listed.databases, vec!["app", "postgres"]);

    // Server error text must never leak in RPC errors.
    let err_pg = TinyPg::start(&[], Some("secret-server-host-detail")).await;
    let err_saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            pb::SaveConnectionRequest { connection: db_conn("err-list", err_pg.addr.port(), String::new()).into(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let err_id = err_saved.connection.into_option().unwrap().id;
    let err: Result<pb::ListDatabasesResponse, CallError> = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ListDatabases",
            pb::ListDatabasesRequest { id: err_id, ..Default::default() },
            Some(DEADLINE),
        )
        .await;
    let call_err = err.err().unwrap();
    assert_eq!(call_err.code, "unavailable");
    assert_eq!(call_err.host_message.as_deref(), Some("list databases"));
    let msg = call_err.host_message.unwrap_or_default();
    assert!(!msg.contains("secret-server-host-detail"), "{msg}");

    host.stop().await;
}
