//! A client of the host's socket over plain HTTP/1.1, which also sends what a well-behaved client
//! would not: half a request, a second Hello, a body over a limit.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_rpc::{decode_message, encode_message, RpcMessage};

/// What one read may take; a state that does not come fails the test instead of hanging it.
pub(crate) const DEADLINE: Duration = Duration::from_secs(30);
const HOST: &str = "/fugue.host.v1.HostService/";

/// A refused call: the Connect code and the host's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) code: String,
    pub(crate) message: String,
}

impl Refusal {
    fn read(body: &[u8]) -> Self {
        let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        let value = value.get("error").unwrap_or(&value);
        let text = |key: &str| value.get(key).and_then(|v| v.as_str()).unwrap_or_default().to_owned();
        Self { code: text("code"), message: text("message") }
    }
}

/// One connection. The host's lease of a client is the connection, so it lasts as long as this.
pub(crate) struct Conn {
    reader: BufReader<UnixStream>,
}

struct Head {
    status: u16,
    length: Option<usize>,
    chunked: bool,
}

impl Conn {
    pub(crate) fn open(socket: &Path) -> Self {
        let stream = UnixStream::connect(socket).unwrap();
        stream.set_read_timeout(Some(DEADLINE)).unwrap();
        stream.set_write_timeout(Some(DEADLINE)).unwrap();
        Self { reader: BufReader::new(stream) }
    }

    fn write(&mut self, bytes: &[u8]) {
        self.reader.get_mut().write_all(bytes).unwrap();
    }

    fn head(&mut self, procedure: &str, content_type: &str, length: usize, extra: &str) {
        let head = format!(
            "POST {procedure} HTTP/1.1\r\nHost: fugue\r\nContent-Type: {content_type}\r\n\
             Connect-Protocol-Version: 1\r\nContent-Length: {length}\r\n{extra}\r\n"
        );
        self.write(head.as_bytes());
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        assert!(self.reader.read_line(&mut line).unwrap() > 0, "the host closed the connection");
        line.trim_end().to_owned()
    }

    fn response_head(&mut self) -> Head {
        let status = self.line().split(' ').nth(1).unwrap().parse().unwrap();
        let mut head = Head { status, length: None, chunked: false };
        loop {
            let line = self.line().to_ascii_lowercase();
            if line.is_empty() {
                return head;
            }
            if let Some(length) = line.strip_prefix("content-length:") {
                head.length = Some(length.trim().parse().unwrap());
            }
            head.chunked |= line.starts_with("transfer-encoding:") && line.contains("chunked");
        }
    }

    fn exact(&mut self, length: usize) -> Vec<u8> {
        let mut bytes = vec![0; length];
        self.reader.read_exact(&mut bytes).unwrap();
        bytes
    }

    fn chunk(&mut self) -> Vec<u8> {
        let size = usize::from_str_radix(self.line().split(';').next().unwrap(), 16).unwrap();
        let bytes = self.exact(size);
        self.line();
        bytes
    }

    /// A request with a body of `content_type`, and the status and body of the answer.
    pub(crate) fn post(&mut self, procedure: &str, content_type: &str, body: &[u8]) -> (u16, Vec<u8>) {
        self.head(procedure, content_type, body.len(), "");
        self.write(body);
        let head = self.response_head();
        if let Some(length) = head.length {
            return (head.status, self.exact(length));
        }
        assert!(head.chunked, "an answer of no known length");
        let mut bytes = Vec::new();
        loop {
            let chunk = self.chunk();
            if chunk.is_empty() {
                return (head.status, bytes);
            }
            bytes.extend(chunk);
        }
    }

    /// A unary call of `procedure`, such as `/fugue.host.v1.HostService/Hello`.
    pub(crate) fn call<Q: RpcMessage, A: RpcMessage>(&mut self, procedure: &str, request: &Q) -> Result<A, Refusal> {
        let (status, body) = self.post(procedure, "application/proto", &encode_message(request));
        match status {
            200 => Ok(decode_message(&body).unwrap()),
            _ => Err(Refusal::read(&body)),
        }
    }

    pub(crate) fn hello(&mut self, kind: hostpb::ClientKind) -> Result<hostpb::HelloResponse, Refusal> {
        let request = hostpb::HelloRequest {
            client_name: "black-box".to_owned(),
            supported_api_versions: vec!["v1".to_owned()],
            client_kind: kind.into(),
            ..Default::default()
        };
        self.call(&format!("{HOST}Hello"), &request)
    }

    /// Starts a `Hello` and keeps its body back, which is returned: the request is under way once
    /// the host asks for the body.
    pub(crate) fn hold_hello(&mut self) -> Vec<u8> {
        let request = hostpb::HelloRequest {
            client_name: "held".to_owned(),
            supported_api_versions: vec!["v1".to_owned()],
            client_kind: hostpb::ClientKind::CLIENT_KIND_CLI.into(),
            ..Default::default()
        };
        let body = encode_message(&request);
        self.head(&format!("{HOST}Hello"), "application/proto", body.len(), "Expect: 100-continue\r\n");
        assert!(self.line().contains("100 Continue"));
        self.line();
        body
    }

    /// Sends the body that was held back, and returns the status of the answer.
    pub(crate) fn finish(&mut self, body: &[u8]) -> u16 {
        self.write(body);
        self.response_head().status
    }

    /// Opens a server stream; the connection is the stream's from here on.
    pub(crate) fn stream<Q: RpcMessage>(mut self, procedure: &str, request: &Q) -> Stream {
        let message = encode_message(request);
        let mut body = vec![0];
        body.extend(u32::try_from(message.len()).unwrap().to_be_bytes());
        body.extend(message);
        self.head(procedure, "application/connect+proto", body.len(), "");
        self.write(&body);
        Stream { conn: self, head: false, pending: Vec::new() }
    }
}

pub(crate) struct Stream {
    conn: Conn,
    head: bool,
    pending: Vec<u8>,
}

/// What a stream gives next.
#[derive(Debug)]
pub(crate) enum Next<A> {
    Message(A),
    /// The stream ended, refused or not.
    End(Option<Refusal>),
}

impl Stream {
    /// Bytes of the answer that are there to read without waiting.
    pub(crate) fn has_answered(&mut self) -> bool {
        let socket = self.conn.reader.get_mut();
        socket.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut answered = !self.pending.is_empty();
        // The head comes with the first message or the end.
        if !answered {
            answered = self.conn.reader.fill_buf().is_ok_and(|bytes| !bytes.is_empty());
        }
        self.conn.reader.get_mut().set_read_timeout(Some(DEADLINE)).unwrap();
        answered
    }

    fn fill(&mut self, length: usize) {
        while self.pending.len() < length {
            let chunk = self.conn.chunk();
            assert!(!chunk.is_empty(), "the stream stopped in the middle of a message");
            self.pending.extend(chunk);
        }
    }

    pub(crate) fn next<A: RpcMessage>(&mut self) -> Next<A> {
        if !self.head {
            let head = self.conn.response_head();
            assert_eq!(head.status, 200);
            assert!(head.chunked);
            self.head = true;
        }
        self.fill(5);
        let (flags, length) = (self.pending[0], u32::from_be_bytes(self.pending[1..5].try_into().unwrap()) as usize);
        self.fill(5 + length);
        let body: Vec<u8> = self.pending.drain(..5 + length).skip(5).collect();
        if flags & 2 == 0 {
            return Next::Message(decode_message(&body).unwrap());
        }
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        Next::End(value.get("error").map(|_| Refusal::read(&body)))
    }

    pub(crate) fn message<A: RpcMessage + std::fmt::Debug>(&mut self) -> A {
        match self.next::<A>() {
            Next::Message(message) => message,
            Next::End(refusal) => panic!("the stream ended: {refusal:?}"),
        }
    }
}
