//! What a process of a session does with its token: this test binary, started by the scripted
//! vendor. It publishes what it saw into the scratch home; its parent test judges it.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::time::Duration;

use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::sessiontools::v1 as toolspb;
use fugue_proto::generated::fugue::vendors::v1 as vendorpb;

use crate::support::{until, HOSTD};
use crate::wire::{Conn, Stream};

const TOOLS: &str = "/fugue.sessiontools.v1.SessionToolService/";
const HOME: &str = "FUGUE_BLACK_BOX_HOME";
const TOKEN: &str = "FUGUE_SESSION_TOKEN";

fn publish(home: &Path, name: &str, value: &str) {
    let unfinished = home.join(format!("{name}.tmp"));
    fs::write(&unfinished, value).unwrap();
    fs::rename(unfinished, home.join(name)).unwrap();
}

fn told(home: &Path, name: &str) {
    until(&format!("the test says {name}"), || home.join(name).exists());
}

fn attach(socket: &Path, token: &str) -> Conn {
    let mut conn = Conn::open(socket);
    let request = toolspb::AttachRequest { session_token: token.to_owned(), ..Default::default() };
    let _: toolspb::AttachResponse = conn.call(&format!("{TOOLS}Attach"), &request).unwrap();
    conn
}

fn code_of<Q: fugue_rpc::RpcMessage>(conn: &mut Conn, procedure: &str, request: &Q) -> String {
    conn.call::<_, hostpb::HelloResponse>(procedure, request).err().map(|refusal| refusal.code).unwrap_or_default()
}

fn write_entry(label: &str) -> String {
    format!(r#"{{"op":"add","kind":"note","label":"{label}","summary":"s"}}"#)
}

/// Attaches, names its tools, is refused everything of a client, then holds a heavy slot until it
/// is told to write through the bridge.
#[test]
#[ignore = "started by the scripted vendor of a session"]
fn a_child_of_a_session() {
    let Some(home) = std::env::var_os(HOME).map(PathBuf::from) else { return };
    let socket = PathBuf::from(fs::read_to_string(home.join("socket")).unwrap());
    let token = std::env::var(TOKEN).unwrap();
    publish(&home, "token", &token);

    let mut hello = Conn::open(&socket);
    let said = hello.hello(hostpb::ClientKind::CLIENT_KIND_CLI).err().map(|refusal| refusal.code).unwrap_or_default();
    publish(&home, "hello", &said);

    let mut session = attach(&socket, &token);
    let listed: toolspb::ListToolsResponse = session.call(&format!("{TOOLS}ListTools"), &toolspb::ListToolsRequest::default()).unwrap();
    publish(&home, "tools", &listed.tools.iter().map(|tool| tool.name.clone()).collect::<Vec<_>>().join("\n"));
    let refused = [
        code_of(&mut session, "/fugue.vendors.v1.VendorService/ListSessions", &vendorpb::ListSessionsRequest::default()),
        code_of(&mut session, "/fugue.host.v1.HostService/HostStatus", &hostpb::HostStatusRequest::default()),
        code_of(&mut session, "/fugue.host.v1.HostService/Shutdown", &hostpb::ShutdownRequest::default()),
    ];
    publish(&home, "refused", &refused.join(" "));

    let mut slot: Stream =
        attach(&socket, &token).stream(&format!("{TOOLS}AcquireHeavySlot"), &toolspb::AcquireHeavySlotRequest::default());
    assert!(slot.message::<toolspb::AcquireHeavySlotResponse>().acquired);
    publish(&home, "slot-held", "");
    told(&home, "use-the-bridge");
    drop(slot);
    bridge(&home, &socket);
    // Until the session ends this process.
    std::thread::sleep(Duration::from_secs(60));
}

struct Bridge {
    process: std::process::Child,
    input: ChildStdin,
    output: BufReader<std::process::ChildStdout>,
}

impl Bridge {
    /// The bridge of the workspace build, which stands beside the host.
    fn start(socket: &Path) -> Self {
        let binary = Path::new(HOSTD).with_file_name("fugue-mcp-bridge");
        let mut command = Command::new(binary);
        command.arg("mcp-bridge").arg("--socket").arg(socket).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut process = command.spawn().unwrap();
        let (input, output) = (process.stdin.take().unwrap(), BufReader::new(process.stdout.take().unwrap()));
        let mut bridge = Self { process, input, output };
        bridge.tell(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"black-box","version":"1"}}}"#);
        let home = std::env::var_os(HOME).map(PathBuf::from).unwrap();
        publish(&home, "server", &bridge.answer());
        bridge.tell(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        bridge
    }

    fn tell(&mut self, line: &str) {
        writeln!(self.input, "{line}").unwrap();
    }

    fn write(&mut self, id: u32, label: &str) {
        let arguments = write_entry(label);
        self.tell(&format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"fugue_memory_write","arguments":{arguments}}}}}"#
        ));
    }

    fn answer(&mut self) -> String {
        let mut line = String::new();
        assert!(self.output.read_line(&mut line).unwrap() > 0, "the bridge closed its output");
        line
    }
}

/// One write that is allowed, one the vendor cancels while its card is open, and one whose bridge
/// is killed under it.
fn bridge(home: &Path, socket: &Path) {
    let mut bridge = Bridge::start(socket);
    bridge.write(2, "allowed");
    publish(home, "allowed", &bridge.answer());
    bridge.write(3, "cancelled");
    told(home, "cancel");
    bridge.tell(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":3}}"#);
    told(home, "go-on");
    bridge.write(4, "killed");
    told(home, "kill");
    bridge.process.kill().unwrap();
    bridge.process.wait().unwrap();
}
