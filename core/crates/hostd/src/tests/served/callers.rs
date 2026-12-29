//! Who may call what: every method the host routes, from a connection that said no `Hello` and from
//! each kind of client that is not the desktop app. The requests are empty, so that nothing is
//! done: a method that answers anything but `permission_denied` let the caller in.

use std::future::Future;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use super::*;

/// The methods for the desktop app alone, by service, with the words another client is refused
/// in. `*`: every method of the service.
const APP_ONLY: [(&str, &str, &str); 10] = [
    ("fugue.appstate.v1.AppStateService", "*", APP_STATE),
    ("fugue.database.v1.DatabaseService", "*", "only the app client may manage database connections"),
    ("fugue.interaction.v1.InteractionService", "*", "only the desktop app may list and answer interaction requests"),
    ("fugue.ssh.v1.SshConfigService", "*", "only the app client may manage SSH configurations"),
    ("fugue.memory.v1.MemoryService", "ApplyImport PreviewImport", APP_STATE),
    // A put is refused too, after its request is read: `secrets_rpc` holds that with a whole one.
    ("fugue.secrets.v1.SecretService", "DeleteSecret ListSecrets", "only the app client may access the secret store"),
    ("fugue.vendors.v1.VendorService", "SendWaitingNow", "only the app client may send a waiting message now"),
    ("fugue.transcript.v1.TranscriptService", "ReadMessageAttachment", "only the app client may read an attachment"),
    (
        "fugue.workspace.v1.WorkspaceService",
        "FindWorkspaceFiles ListWorkspaceDir ReadLocalFile ReadLocalImage ReadTurnBaseline ReadWorkspaceFile SetOpenFiles \
         WriteWorkspaceFile",
        "only the app client may read workspace files",
    ),
    ("fugue.workspace.v1.WorkspaceService", "PatchWorkspaceConfig", "only the app client may patch workspace configuration"),
];
const APP_STATE: &str = "only the app client may use the app state";
const NO_HELLO: &str = "call hello before any other rpc";
const NOT_ITS_TOPIC: &str = "the topic is not available to this principal";
/// For a session alone, whoever says `Hello`.
const SESSION_TOOLS: &str = "fugue.sessiontools.v1.SessionToolService/";
const HELLO: &str = "fugue.host.v1.HostService/Hello";
/// Not asked by a client that said `Hello`: one would drain the host under test, one holds a slot
/// as long as it is read, and one takes a topic (`subscribers_…` below).
const NOT_BY_A_CLIENT: [&str; 3] =
    ["fugue.host.v1.HostService/Shutdown", "fugue.host.v1.HostService/AcquireHeavySlot", "fugue.host.v1.HostService/Subscribe"];
const REFUSED: &str = "permission_denied";

/// The words a client that is not the app is refused `procedure` in, `None` for a method it reaches.
fn app_only(procedure: &str) -> Option<&'static str> {
    let (service, method) = procedure.split_once('/').unwrap();
    let listed = |methods: &str| methods == "*" || methods.split_ascii_whitespace().any(|listed| listed == method);
    APP_ONLY.iter().find(|(name, methods, _)| *name == service && listed(methods)).map(|(_, _, words)| *words)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_said_no_hello_is_refused_by_every_method() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let mut served = Vec::new();
    for procedure in host.procedures.iter().filter(|procedure| *procedure != HELLO) {
        let (code, _) = called(&host, None, procedure).await;
        if code != REFUSED {
            served.push(format!("{procedure}: {code}"));
        }
    }
    assert!(served.is_empty(), "answered to a stranger: {served:#?}");
    assert!(host.procedures.len() > 100, "{}", host.procedures.len());
    // A topic that is there: an unknown one is denied to everybody.
    let stranger = subscribed(&host, None, "host").await;
    assert_eq!(stranger, Some((REFUSED.to_owned(), NO_HELLO.to_owned())));
    host.stop().await;
}

/// The command line, the terminal interface and the app without its window reach every method but
/// those of the app, and the app reaches those too.
#[tokio::test(flavor = "multi_thread")]
async fn each_kind_of_client_reaches_its_own_methods_and_no_other() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let procedures: Vec<&String> = host
        .procedures
        .iter()
        .filter(|procedure| *procedure != HELLO && !NOT_BY_A_CLIENT.contains(&procedure.as_str()) && !procedure.starts_with(SESSION_TOOLS))
        .collect();
    // Not vacuous: every name of the table is a method the host routes.
    for (service, methods, _) in APP_ONLY {
        let named: Vec<String> = methods.split_ascii_whitespace().map(|method| format!("{service}/{method}")).collect();
        assert!(named.iter().all(|name| name.ends_with("/*") || host.procedures.contains(name)), "{named:?}");
        assert!(procedures.iter().any(|procedure| procedure.starts_with(service)), "{service}");
    }
    let mut wrong = Vec::new();
    for kind in ["CLIENT_KIND_CLI", "CLIENT_KIND_TUI", "CLIENT_KIND_APP_BACKGROUND", "CLIENT_KIND_APP"] {
        for procedure in &procedures {
            let (code, message) = called(&host, Some(kind), procedure).await;
            let right = match app_only(procedure).filter(|_| kind != "CLIENT_KIND_APP") {
                Some(words) => code == REFUSED && message == words,
                None => code != REFUSED,
            };
            if !right {
                wrong.push(format!("{kind} {procedure}: {code} {message}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    host.stop().await;
}

/// The code and the message `procedure` refuses `request` with, `ok` and the body for none, on a
/// connection of a client of `kind`.
pub(super) async fn answered(host: &Host, kind: &str, procedure: &str, request: &str) -> (String, String) {
    let answer = ask(host, Some(kind), procedure, "application/json", request.as_bytes()).await;
    let body = || answer.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned();
    refusal_in(&answer).unwrap_or_else(|| ("ok".to_owned(), body()))
}

/// A JSON string's content, up to the quote that ends it.
fn until_quote(rest: &str) -> String {
    let mut escaped = false;
    let end = rest.find(|c| {
        let ends = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        ends
    });
    rest[..end.unwrap_or(rest.len())].to_owned()
}

/// The answer to an empty request, and whether the method is a stream.
pub(super) async fn either_way<F: Future<Output = String>>(mut call: impl FnMut(&'static str, Vec<u8>) -> F) -> (String, bool) {
    let answer = call("application/json", b"{}".to_vec()).await;
    // A streaming method is not found under a unary content type: asked again as a stream.
    if answer.starts_with("HTTP/1.1 501") {
        return (call("application/connect+json", envelope("{}")).await, true);
    }
    assert!(answer.starts_with("HTTP/1.1 "), "{answer}");
    (answer, false)
}

/// One message of a stream: a flag byte, its length and the message.
pub(super) fn envelope(message: &str) -> Vec<u8> {
    let mut envelope = vec![0];
    envelope.extend(u32::try_from(message.len()).unwrap().to_be_bytes());
    envelope.extend(message.as_bytes());
    envelope
}

/// The error code and message `procedure` answers an empty request with, `ok` for none, on a
/// connection of a client of `kind`.
async fn called(host: &Host, kind: Option<&str>, procedure: &str) -> (String, String) {
    let (answer, _) = either_way(|content_type, body| async move { ask(host, kind, procedure, content_type, &body).await }).await;
    refusal_in(&answer).unwrap_or_else(|| ("ok".to_owned(), String::new()))
}

fn refusal_in(answer: &str) -> Option<(String, String)> {
    let message = answer.split(r#""message":""#).nth(1).map(until_quote).unwrap_or_default();
    code_in(answer).map(|code| (code, message))
}

pub(super) fn code_in(answer: &str) -> Option<String> {
    answer.split(r#""code":""#).nth(1).and_then(|rest| rest.split('"').next()).map(str::to_owned)
}

/// A connection, whose `Hello` as `kind` was answered.
pub(super) async fn hello(host: &Host, kind: Option<&str>) -> UnixStream {
    let mut stream = UnixStream::connect(&host.socket).await.unwrap();
    if let Some(kind) = kind {
        let message = format!(r#"{{"clientName":"t","supportedApiVersions":["v1"],"clientKind":"{kind}"}}"#);
        send(&mut stream, HELLO, "application/json", "", message.as_bytes()).await;
        let mut seen = Vec::new();
        while !seen.windows(9).any(|window| window == b"hostVersi") {
            let mut chunk = [0; 1024];
            let read = tokio::time::timeout(DEADLINE, stream.read(&mut chunk)).await.unwrap().unwrap();
            assert!(read > 0, "the Hello of {kind} was not answered");
            seen.extend_from_slice(&chunk[..read]);
        }
    }
    stream
}

pub(super) async fn ask(host: &Host, kind: Option<&str>, procedure: &str, content_type: &str, body: &[u8]) -> String {
    let mut stream = hello(host, kind).await;
    exchange(&mut stream, procedure, content_type, body).await
}

/// The whole answer to one request, after which the host closes the connection.
pub(super) async fn exchange(stream: &mut UnixStream, procedure: &str, content_type: &str, body: &[u8]) -> String {
    send(stream, procedure, content_type, "connection: close\r\n", body).await;
    let mut answer = Vec::new();
    let read = tokio::time::timeout(DEADLINE, stream.read_to_end(&mut answer)).await;
    assert!(matches!(read, Ok(Ok(_))), "{procedure} was not answered");
    String::from_utf8_lossy(&answer).into_owned()
}

pub(super) async fn send(stream: &mut UnixStream, procedure: &str, content_type: &str, extra: &str, body: &[u8]) {
    let head = format!(
        "POST /{procedure} HTTP/1.1\r\nhost: fugue\r\n{extra}content-type: {content_type}\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    // A body past the host's limit is answered before it is all taken.
    if let Err(error) = stream.write_all(&[head.as_bytes(), body].concat()).await {
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{procedure}");
    }
}

/// The topics of the app are subscribed by the app alone.
#[tokio::test(flavor = "multi_thread")]
async fn subscribers_that_are_not_the_app_are_refused_its_topics() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    for topic in ["interaction", "appstate", "workspace_files", "ssh"] {
        for kind in ["CLIENT_KIND_CLI", "CLIENT_KIND_TUI", "CLIENT_KIND_APP_BACKGROUND"] {
            let refused = Some((REFUSED.to_owned(), NOT_ITS_TOPIC.to_owned()));
            assert_eq!(subscribed(&host, Some(kind), topic).await, refused, "{kind} {topic}");
        }
        assert_eq!(subscribed(&host, Some("CLIENT_KIND_APP"), topic).await, None, "{topic}");
    }
    assert_eq!(subscribed(&host, Some("CLIENT_KIND_CLI"), "host").await, None);
    host.stop().await;
}

/// What a subscription is refused with, `None` for one that is open with its snapshot.
pub(super) async fn subscribed(host: &Host, kind: Option<&str>, topic: &str) -> Option<(String, String)> {
    let mut stream = hello(host, kind).await;
    let request = envelope(&format!(r#"{{"topic":"{topic}"}}"#));
    send(&mut stream, "fugue.host.v1.HostService/Subscribe", "application/connect+json", "", &request).await;
    let mut seen = String::new();
    // The first message is the snapshot; a refusal ends the stream with its code.
    while !seen.contains(r#""snapshot""#) && !seen.contains(r#""code""#) {
        let mut chunk = [0; 4096];
        let read = tokio::time::timeout(DEADLINE, stream.read(&mut chunk)).await.unwrap().unwrap();
        assert!(read > 0, "{kind:?} {topic}: {seen}");
        seen.push_str(&String::from_utf8_lossy(&chunk[..read]));
    }
    refusal_in(&seen)
}
