//! Direct and SSH-tunnelled `TestConnection` tests over the served router.

use std::net::SocketAddr;

use fugue_proto::generated::fugue::ssh::v1 as sshpb;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{started, Host, DEADLINE};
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

async fn write_frame(s: &mut tokio::net::TcpStream, tag: u8, body: &[u8]) {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

impl TinyPg {
    async fn start(version: &'static str) -> Self {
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
                    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                    write_frame(&mut s, b'Z', b"I").await;
                    loop {
                        let mut fh = [0u8; 5];
                        if s.read_exact(&mut fh).await.is_err() {
                            return;
                        }
                        let flen = u32::from_be_bytes([fh[1], fh[2], fh[3], fh[4]]) as usize;
                        let mut body = vec![0u8; flen.saturating_sub(4)];
                        if !body.is_empty() && s.read_exact(&mut body).await.is_err() {
                            return;
                        }
                        if fh[0] == b'X' {
                            return;
                        }
                        if fh[0] == b'Q' {
                            let sql = String::from_utf8_lossy(body.split(|&b| b == 0).next().unwrap_or(&[]));
                            let val = if sql.eq_ignore_ascii_case("SELECT 1") { "1" } else { version };
                            let mut row = Vec::new();
                            row.extend_from_slice(&1i16.to_be_bytes());
                            row.extend_from_slice(&i32::try_from(val.len()).unwrap().to_be_bytes());
                            row.extend_from_slice(val.as_bytes());
                            write_frame(&mut s, b'D', &row).await;
                            write_frame(&mut s, b'C', b"SELECT 1\0").await;
                            write_frame(&mut s, b'Z', b"I").await;
                        }
                    }
                });
            }
        });
        Self { addr, task }
    }
}

/// Calls `DatabaseService/TestConnection` as a Connect server stream and collects parsed JSON events.
async fn stream_test(host: &Host, body: &Value) -> (Vec<Value>, Value) {
    let request = super::super::callers::envelope(&body.to_string());
    let procedure = "fugue.database.v1.DatabaseService/TestConnection";
    let answer = super::super::callers::ask(host, Some("CLIENT_KIND_APP"), procedure, "application/connect+json", &request).await;
    assert!(!answer.contains(PASSWORD), "{answer}");
    let starts = |needle| answer.match_indices(needle).map(|(at, _)| at);
    let mut offsets: Vec<usize> = starts(r#"{"step":{"#).chain(starts(r#"{"result":"#)).collect();
    offsets.sort_unstable();
    let parse = |at| serde_json::Deserializer::from_str(&answer[at..]).into_iter::<Value>().next().unwrap().unwrap();
    let messages: Vec<Value> = offsets.into_iter().map(parse).collect();
    let (last, before) = messages.split_last().unwrap();
    (before.to_vec(), last["result"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_connection_direct_and_through_ssh_tunnel() {
    let (host, app) = started().await;
    let pg = TinyPg::start("17.4-rpc").await;

    // 1. Direct TestConnection succeeds and streams steps + server_version.
    let direct_body = json!({
        "connection": {
            "name": "direct-pg",
            "engine": "DB_ENGINE_POSTGRES",
            "host": "127.0.0.1",
            "port": pg.addr.port(),
            "user": "app",
            "envLabel": "dev",
            "auth": "DB_AUTH_NONE",
            "saveMode": "DB_SAVE_MODE_NEVER",
            "scopeKind": "DB_SCOPE_KIND_GLOBAL",
            "ssl": { "mode": "DB_SSL_MODE_DISABLE" }
        }
    });
    let (steps, res) = stream_test(&host, &direct_body).await;
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["serverVersion"], "17.4-rpc");
    assert_eq!(steps.len(), 5, "{steps:?}");

    // 2. Tunnelled TestConnection through fake SSH server: unknown host key reports TUNNEL step.
    let server = Fake::start(Options::default()).await;
    let ssh_cfg = sshpb::SshConfig {
        name: "db-bastion".to_owned(),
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
    let mut tunneled_body = direct_body;
    tunneled_body["connection"]["sshConfigId"] = json!(ssh_id);

    let (_, bad_res) = stream_test(&host, &tunneled_body).await;
    assert_eq!(bad_res["ok"], Value::Null, "{bad_res}");
    let failed = &bad_res["failed"];
    assert_eq!(failed["step"], "DB_STEP_TUNNEL", "{failed}");
    assert_eq!(failed["errorCode"], "database.tunnel_failed", "{failed}");
    assert_eq!(failed["tunnelErrorCode"], "ssh.host_key_unknown", "{failed}");

    // 3. Trust the host key and retry through the tunnel -> succeeds.
    let _: sshpb::TrustHostKeyResponse = app
        .0
        .unary(
            "/fugue.ssh.v1.SshConfigService/TrustHostKey",
            sshpb::TrustHostKeyRequest { id: ssh_id, fingerprint: server.fingerprint(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let (tun_steps, tun_res) = stream_test(&host, &tunneled_body).await;
    assert_eq!(tun_res["ok"], true, "{tun_res}");
    assert_eq!(tun_res["serverVersion"], "17.4-rpc");
    assert_eq!(tun_steps[0]["step"]["step"], "DB_STEP_TUNNEL", "{tun_steps:?}");
    assert_eq!(tun_steps[0]["step"]["status"], "DB_STEP_STATUS_OK", "{tun_steps:?}");

    host.stop().await;
}
