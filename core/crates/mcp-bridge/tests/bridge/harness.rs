//! A stub `SessionToolService` on a real private Unix socket, and the bridge binary driven over its stdio.

#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_proto::generated::fugue::sessiontools::v1::{
    AttachRequest, AttachResponse, CallToolRequest, CallToolResponse, GetInstructionsRequest, GetInstructionsResponse, ListToolsRequest,
    ListToolsResponse, Tool,
};
use fugue_rpc::{ConnectionHooks, ConnectionId, ErrorCode, RpcError, RpcRouter, ShutdownHandle, UnixServerBuilder};
use serde_json::Value;
use tokio::sync::Semaphore;

pub const TOKEN: &str = "bridge-test-token";
const SERVICE: &str = "fugue.sessiontools.v1.SessionToolService";
/// A guard against a hang, not a speed limit: generous, as the machine may be loaded.
pub const WAIT: Duration = Duration::from_secs(120);

/// What the stub saw, and the gate a `held` call waits on.
pub struct Stub {
    pub held_started: AtomicUsize,
    pub held_dropped: Arc<AtomicUsize>,
    pub release: Semaphore,
    pub instructions: Option<&'static str>,
    pub instructions_asked: AtomicUsize,
}

/// Makes the stub never answer `GetInstructions`.
pub const NEVER: &str = "never";
/// Makes the stub answer `GetInstructions` once released.
pub const HELD: &str = "held";

struct Dropped(Arc<AtomicUsize>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn tool(name: &str, schema: &str) -> Tool {
    Tool { name: name.to_owned(), input_schema: schema.as_bytes().to_vec(), ..Default::default() }
}

fn router(stub: &Arc<Stub>) -> RpcRouter {
    let calls = Arc::clone(stub);
    let overview = Arc::clone(stub);
    RpcRouter::new()
        .route_unary(SERVICE, "Attach", |_, req: AttachRequest| async move {
            if req.session_token != TOKEN {
                return Err(RpcError::new(ErrorCode::PermissionDenied, "the session token is not valid"));
            }
            Ok(AttachResponse { session_id: "s1".to_owned(), role: "assistant".to_owned(), ..Default::default() })
        })
        .route_unary(SERVICE, "ListTools", |_, _: ListToolsRequest| async move {
            let mut described = tool("with_schema", r#"{"type":"object","required":["a"],"properties":{"z":{},"a":{}}}"#);
            described.description = "d".to_owned();
            let tools = vec![described, tool("without_schema", ""), tool("list_schema", "[1]"), tool("fugue_memory_search", "")];
            Ok(ListToolsResponse { tools, ..Default::default() })
        })
        .route_unary(SERVICE, "GetInstructions", move |_, _: GetInstructionsRequest| {
            let stub = Arc::clone(&overview);
            async move {
                stub.instructions_asked.fetch_add(1, Ordering::SeqCst);
                match stub.instructions {
                    Some(NEVER) => std::future::pending().await,
                    Some(HELD) => {
                        stub.release.acquire().await.unwrap().forget();
                        Ok(GetInstructionsResponse { instructions: HELD.to_owned(), ..Default::default() })
                    }
                    Some(text) => Ok(GetInstructionsResponse { instructions: text.to_owned(), ..Default::default() }),
                    None => Err(RpcError::new(ErrorCode::Unavailable, "overview unavailable")),
                }
            }
        })
        .route_unary(SERVICE, "CallTool", move |_, req: CallToolRequest| {
            let stub = Arc::clone(&calls);
            async move {
                match req.name.as_str() {
                    "refused" => return Err(RpcError::new(ErrorCode::NotFound, "the tool is not available to this session")),
                    "held" => {
                        let _dropped = Dropped(Arc::clone(&stub.held_dropped));
                        stub.held_started.fetch_add(1, Ordering::SeqCst);
                        stub.release.acquire().await.unwrap().forget();
                    }
                    "huge" => return Ok(CallToolResponse { text: "x".repeat(32 << 20), ..Default::default() }),
                    _ => {}
                }
                let text = format!("{}:{}", req.name, String::from_utf8_lossy(&req.arguments));
                Ok(CallToolResponse { text, is_error: req.name == "denied", ..Default::default() })
            }
        })
}

/// The stub holds every connection's lease, as the host does for an attached bridge.
struct Leased;

impl ConnectionHooks for Leased {
    fn is_leased(&self, _id: ConnectionId) -> bool {
        true
    }
}

pub struct Host {
    pub stub: Arc<Stub>,
    pub dir: PathBuf,
    pub socket: PathBuf,
    shutdown: ShutdownHandle,
    server: Option<tokio::task::JoinHandle<()>>,
}

impl Host {
    pub fn start(instructions: Option<&'static str>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("fgb-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.join("s.sock");
        let stub = Arc::new(Stub {
            held_started: AtomicUsize::new(0),
            held_dropped: Arc::new(AtomicUsize::new(0)),
            release: Semaphore::new(0),
            instructions,
            instructions_asked: AtomicUsize::new(0),
        });
        let config = UnixServerBuilder::new().socket_path(&socket).drain_timeout(Duration::from_millis(100)).build().unwrap();
        let bound = fugue_rpc::BoundUnixServer::bind(config).unwrap();
        let (shutdown, seen) = ShutdownHandle::new();
        let routes = router(&stub);
        let server = tokio::spawn(async move {
            bound.serve(routes, seen, Arc::new(Leased)).await.unwrap();
        });
        Self { stub, dir, socket, shutdown, server: Some(server) }
    }

    pub async fn stop(&mut self) {
        self.shutdown.trigger(true);
        if let Some(server) = self.server.take() {
            server.await.unwrap();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shutdown.trigger(true);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn command(args: &[&str], token: Option<&str>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fugue-mcp-bridge"));
    command.args(args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(token) = token {
        command.env("FUGUE_SESSION_TOKEN", token);
    }
    command
}

pub struct Bridge {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<std::io::Result<String>>,
}

impl Bridge {
    pub fn start(host: &Host) -> Self {
        let socket = host.socket.to_str().unwrap();
        let mut child = command(&["mcp-bridge", "--socket", socket], Some(TOKEN)).spawn().unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (send, lines) = channel();
        std::thread::spawn(move || stdout.lines().try_for_each(|line| send.send(line)));
        Self { child, stdin, lines }
    }

    /// False once the bridge has closed its end of the pipe.
    pub fn send_bytes(&mut self, bytes: &[u8]) -> bool {
        self.stdin.as_mut().is_some_and(|pipe| pipe.write_all(bytes).is_ok())
    }

    pub fn send(&mut self, line: &str) {
        assert!(self.send_bytes(format!("{line}\n").as_bytes()), "the bridge input is closed");
    }

    pub fn initialize(&mut self, version: &str) -> Value {
        self.send(&format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"{version}","capabilities":{{}},"clientInfo":{{"name":"t","version":"1"}}}}}}"#
        ));
        let reply = self.reply();
        self.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        reply
    }

    pub fn call(&mut self, id: u64, name: &str) {
        self.send(&format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{{}}}}}}"#));
    }

    pub fn reply_line(&mut self) -> String {
        self.lines.recv_timeout(WAIT).unwrap().unwrap()
    }

    pub fn reply(&mut self) -> Value {
        let line = self.reply_line();
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["jsonrpc"], "2.0", "{line}");
        value
    }

    /// Closes the input when asked and returns the exit code and what was logged.
    pub fn finish(&mut self, close_input: bool) -> (Option<i32>, String) {
        if close_input {
            self.stdin = None;
        }
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "the bridge did not exit");
            std::thread::park_timeout(Duration::from_millis(10));
        };
        let mut log = String::new();
        self.child.stderr.take().unwrap().read_to_string(&mut log).unwrap();
        assert!(!log.contains(TOKEN), "the token reached the log: {log}");
        (status.code(), log)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
