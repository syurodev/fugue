//! Direct and SSH-tunnelled MySQL `TestConnection` tests over the served router.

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

struct TinyMySql {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for TinyMySql {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_pkt(s: &mut tokio::net::TcpStream, seq: u8, body: &[u8]) {
    let len = body.len();
    let mut buf = Vec::with_capacity(4 + len);
    buf.push((len & 0xFF) as u8);
    buf.push(((len >> 8) & 0xFF) as u8);
    buf.push(((len >> 16) & 0xFF) as u8);
    buf.push(seq);
    buf.extend_from_slice(body);
    let _ = s.write_all(&buf).await;
    let _ = s.flush().await;
}

async fn read_pkt(s: &mut tokio::net::TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 4];
    s.read_exact(&mut hdr).await.ok()?;
    let len = (hdr[0] as usize) | ((hdr[1] as usize) << 8) | ((hdr[2] as usize) << 16);
    let mut body = vec![0u8; len];
    if len > 0 {
        s.read_exact(&mut body).await.ok()?;
    }
    Some((hdr[3], body))
}

fn greeting() -> Vec<u8> {
    // CLIENT_LONG_PASSWORD | PROTOCOL_41 | TRANSACTIONS | SECURE_CONN | PLUGIN_AUTH | LENENC | DEPRECATE_EOF
    let caps: u32 = 0x01 | 0x0200 | 0x2000 | 0x8000 | 0x0008_0000 | 0x0020_0000 | 0x0100_0000;
    let mut p = vec![10];
    p.extend_from_slice(b"8.4.3-rpc\0");
    p.extend_from_slice(&1u32.to_le_bytes());
    p.extend_from_slice(b"12345678");
    p.push(0);
    p.extend_from_slice(&(caps as u16).to_le_bytes());
    p.push(45);
    p.extend_from_slice(&2u16.to_le_bytes());
    p.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
    p.push(21);
    p.extend_from_slice(&[0u8; 10]);
    p.extend_from_slice(b"901234567890\0");
    p.extend_from_slice(b"mysql_native_password\0");
    p
}

fn text_result(val: &str) -> Vec<Vec<u8>> {
    let mut col = Vec::new();
    for field in [b"def".as_slice(), b"", b"", b"", b"v", b""] {
        col.push(field.len() as u8);
        col.extend_from_slice(field);
    }
    col.push(0x0c);
    col.extend_from_slice(&[45, 0, 128, 0, 0, 0, 0xFD, 0, 0, 0, 0, 0]);
    let mut row = vec![val.len() as u8];
    row.extend_from_slice(val.as_bytes());
    vec![vec![1], col, row, vec![0xFE, 0, 0, 2, 0]]
}

impl TinyMySql {
    async fn start(version: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    write_pkt(&mut s, 0, &greeting()).await;
                    let Some((seq, _)) = read_pkt(&mut s).await else { return };
                    write_pkt(&mut s, seq.wrapping_add(1), &[0x00, 0, 0, 2, 0, 0, 0]).await;
                    while let Some((_, cmd)) = read_pkt(&mut s).await {
                        if cmd.first() == Some(&0x01) {
                            return;
                        }
                        let sql = String::from_utf8_lossy(cmd.get(1..).unwrap_or(&[]));
                        let val = if sql.eq_ignore_ascii_case("SELECT 1") { "1" } else { version };
                        for (i, p) in text_result(val).into_iter().enumerate() {
                            write_pkt(&mut s, (i + 1) as u8, &p).await;
                        }
                    }
                });
            }
        });
        Self { addr, task }
    }
}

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
async fn mysql_test_connection_direct_and_through_ssh_tunnel() {
    let (host, app) = started().await;
    let my = TinyMySql::start("8.4.3-rpc").await;

    let direct_body = json!({
        "connection": {
            "name": "direct-mysql",
            "engine": "DB_ENGINE_MYSQL",
            "host": "127.0.0.1",
            "port": my.addr.port(),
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
    assert_eq!(res["serverVersion"], "8.4.3-rpc");
    assert_eq!(steps.len(), 5, "{steps:?}");

    let server = Fake::start(Options::default()).await;
    let ssh_cfg = sshpb::SshConfig {
        name: "mysql-bastion".to_owned(),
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
    assert_eq!(bad_res["failed"]["step"], "DB_STEP_TUNNEL");
    assert_eq!(bad_res["failed"]["errorCode"], "database.tunnel_failed");
    assert_eq!(bad_res["failed"]["tunnelErrorCode"], "ssh.host_key_unknown");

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
    assert_eq!(tun_res["serverVersion"], "8.4.3-rpc");
    assert_eq!(tun_steps[0]["step"]["step"], "DB_STEP_TUNNEL");
    assert_eq!(tun_steps[0]["step"]["status"], "DB_STEP_STATUS_OK");

    host.stop().await;
}
