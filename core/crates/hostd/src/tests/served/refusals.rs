//! What the services refuse and in which words, over the socket: the codes and messages the Go
//! host answered, which its clients show. What a connection with no `Hello` or of the wrong
//! kind gets is in `callers`.

use super::callers::answered;
use super::*;
use tokio::io::AsyncReadExt as _;
use tokio::net::UnixStream;

const APP: &str = "CLIENT_KIND_APP";
const CLI: &str = "CLIENT_KIND_CLI";
const UNKNOWN_WORKSPACE: &str = "0190d6b2-0000-7000-8000-000000000999";
const VENDORS: &str = "fugue.vendors.v1.VendorService/";
const COMPOSER: &str = "fugue.vendors.v1.ComposerService/";
const TRANSCRIPT: &str = "fugue.transcript.v1.TranscriptService/";

const NOT_LIVE: &str = "the vendor session is not live";
const FAILED: &str = "the vendor session operation failed";
const NO_COMMAND: &str = "command_id is required";
const UNSUPPORTED: &str = "the vendor is not supported yet";
const LONG_VALUE: &str = "a composer request value is too long";
const NO_WORKSPACE: &str = "workspace was not found";
const TREE_LIMITS: &str = "the session tree request is over its limits";
const NO_TRANSCRIPT: &str = "the transcript session does not exist";

pub(super) type Refusal = (&'static str, &'static str, String, &'static str, &'static str);

/// Every row is answered before the test fails, so that one run shows all that differ.
pub(super) async fn all_are_refused(host: &Host, kind: &str, rows: Vec<Refusal>) {
    let mut differ = Vec::new();
    for (service, method, request, code, message) in rows {
        let got = answered(host, kind, &format!("{service}{method}"), &request).await;
        if (got.0.as_str(), got.1.as_str()) != (code, message) {
            differ.push(format!("{method} {:.80}: {got:?}, not ({code}, {message})", request));
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

fn row(service: &'static str, method: &'static str, request: &str, code: &'static str, message: &'static str) -> Refusal {
    (service, method, request.to_owned(), code, message)
}

/// A locked vault starts and steers nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_refuses_what_a_vendor_would_get() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let start = r#"{"commandId":"c1","vendor":"VENDOR_CLAUDE","workspaceId":"w"}"#;
    let steer = r#"{"commandId":"st0","sessionId":"nobody","text":"x"}"#;
    let locked = "the vault is locked";
    all_are_refused(
        &host,
        APP,
        vec![
            row(VENDORS, "StartSession", start, "failed_precondition", locked),
            row(VENDORS, "Steer", steer, "failed_precondition", locked),
            row(COMPOSER, "GetComposerState", r#"{"sessionId":"nobody"}"#, "not_found", NOT_LIVE),
        ],
    )
    .await;
    // What names no content is read while locked.
    for (method, request) in [("ListSessionTree", r#"{"workspaceId":"w"}"#), ("ProbeVendors", "{}"), ("ListSessions", "{}")] {
        assert_eq!(answered(&host, APP, &format!("{VENDORS}{method}"), request).await.0, "ok", "{method}");
    }
    host.stop().await;
}

/// What the vendor is and can do, asked of the CLI again.
#[tokio::test(flavor = "multi_thread")]
async fn a_probe_of_the_vendor_says_what_the_cli_is_and_can_do() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let request = r#"{"vendors":["VENDOR_CLAUDE"],"refresh":true}"#;
    let (code, body) = answered(&host, APP, &format!("{VENDORS}ProbeVendors"), request).await;
    assert_eq!(code, "ok", "{body}");
    let json = &body[body.find('{').unwrap()..=body.rfind('}').unwrap()];
    let probe = serde_json::from_str::<serde_json::Value>(json).unwrap()["probes"][0].clone();
    let said = |field: &str| probe[field].as_str().unwrap_or_default().to_owned();
    let found = [said("vendor"), said("version"), said("login"), said("outcome")];
    assert_eq!(found, ["VENDOR_CLAUDE", "9.9.9", "logged_out", "ok"], "{probe}");
    let can = &probe["capability"];
    for flag in ["perRequestApproval", "interrupt", "steer", "resume", "modelList", "effort", "liveModelSwitch", "liveMcpControl"] {
        assert_eq!(can[flag], true, "{flag}: {probe}");
    }
    assert_eq!(can["permissionModes"], serde_json::json!(["default", "acceptEdits", "plan", "auto", "dontAsk"]));
    assert_eq!(can["permissionModeSwitch"], "PERMISSION_MODE_SWITCH_IMMEDIATE");
    assert_eq!(can["effortSwitch"], "EFFORT_SWITCH_IMMEDIATE");
    let auto = serde_json::json!({ "id": "auto", "label": "Auto", "autoApproves": true });
    assert!(can["permissionModeOptions"].as_array().is_some_and(|options| options.contains(&auto)), "{probe}");
    host.stop().await;
}

/// What names no vendor, no workspace, no session or no command does nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_call_that_names_nothing_is_refused() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let v = |method, request: &str, code, message| row(VENDORS, method, request, code, message);
    // A command id of its own: one that was used for another command is refused for that.
    let nobody = |method: &'static str, extra: &str| {
        let request = format!(r#"{{"commandId":"{method}-nobody","sessionId":"nobody"{extra}}}"#);
        (VENDORS, method, request, "not_found", NOT_LIVE)
    };
    all_are_refused(
        &host,
        APP,
        vec![
            v("StartSession", r#"{"vendor":"VENDOR_CLAUDE","workspaceId":"w"}"#, "invalid_argument", NO_COMMAND),
            v("StartSession", r#"{"commandId":"c2","workspaceId":"w"}"#, "failed_precondition", UNSUPPORTED),
            v(
                "StartSession",
                r#"{"commandId":"c3","vendor":"VENDOR_CLAUDE","workspaceId":"no-such-workspace"}"#,
                "not_found",
                NO_WORKSPACE,
            ),
            v("Send", r#"{"sessionId":"nobody","text":"x"}"#, "invalid_argument", NO_COMMAND),
            v("Send", r#"{"commandId":"s2","sessionId":"nobody"}"#, "invalid_argument", FAILED),
            v("Steer", r#"{"sessionId":"nobody","text":"x"}"#, "invalid_argument", NO_COMMAND),
            v("Steer", r#"{"commandId":"st2","sessionId":"nobody"}"#, "invalid_argument", FAILED),
            v("CloseSession", r#"{"commandId":"x1","sessionId":"nobody"}"#, "not_found", FAILED),
            v("ProbeVendors", r#"{"vendors":["VENDOR_UNSPECIFIED"]}"#, "failed_precondition", UNSUPPORTED),
            nobody("Send", r#","text":"x""#),
            nobody("Interrupt", ""),
            nobody("ResumeSession", ""),
            nobody("Steer", r#","text":"x""#),
            nobody("QueuePrompt", r#","text":"x""#),
            nobody("CancelQueuedPrompts", ""),
            nobody("SetSessionMode", r#","mode":"plan""#),
            nobody("SetSessionModel", r#","model":"default""#),
            nobody("SetSessionEffort", r#","effort":"low""#),
            nobody("StopSessionTask", r#","taskId":"task-1""#),
            nobody("CancelSessionQueued", ""),
            v("GetContextUsage", r#"{"sessionId":"nobody"}"#, "not_found", NOT_LIVE),
            v("GetSessionMcpStatus", r#"{"sessionId":"nobody"}"#, "not_found", NOT_LIVE),
        ],
    )
    .await;
    host.stop().await;
}

/// The composer and the tree take bounded values and answer only for what there is. Every
/// local client reads the tree and the menu.
#[tokio::test(flavor = "multi_thread")]
async fn the_composer_and_the_tree_refuse_what_is_over_their_limits() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let long = "x".repeat(257);
    let draft = |request: String, code, message| (COMPOSER, "GetDraftComposer", request, code, message);
    let too_long = |request: String| draft(request, "invalid_argument", LONG_VALUE);
    let tree = |request: String, message| (VENDORS, "ListSessionTree", request, "invalid_argument", message);
    let files = |file: &str, count: usize| format!(r#"{{"files":[{}]}}"#, vec![file; count].join(","));
    let check = |request: String, message| (COMPOSER, "CheckAttachments", request, "invalid_argument", message);
    all_are_refused(
        &host,
        APP,
        vec![
            too_long(format!(r#"{{"workspaceId":"{long}"}}"#)),
            too_long(format!(r#"{{"query":"{long}"}}"#)),
            too_long(format!(r#"{{"choice":{{"model":"{long}"}}}}"#)),
            too_long(format!(r#"{{"choice":{{"rootName":"{long}"}}}}"#)),
            draft(format!(r#"{{"workspaceId":"{UNKNOWN_WORKSPACE}"}}"#), "not_found", NO_WORKSPACE),
            (COMPOSER, "GetCommandMenu", format!(r#"{{"query":"{long}"}}"#), "invalid_argument", LONG_VALUE),
            row(COMPOSER, "GetCommandMenu", r#"{"sessionId":"nobody"}"#, "not_found", "the vendor session does not exist or is not live"),
            row(COMPOSER, "GetComposerState", "{}", "invalid_argument", "the composer state needs a session"),
            (COMPOSER, "GetComposerState", format!(r#"{{"sessionId":"{long}"}}"#), "invalid_argument", LONG_VALUE),
            row(COMPOSER, "GetComposerState", r#"{"sessionId":"nobody"}"#, "not_found", NOT_LIVE),
            check(files(r#"{"name":"a.txt","mediaType":"text/plain","size":"1"}"#, 65), "too many files to check at once"),
            check(
                files(&format!(r#"{{"name":"{}","mediaType":"text/plain"}}"#, "n".repeat(513)), 1),
                "a file name or media type is too long",
            ),
            tree("{}".to_owned(), "workspace_id is required"),
            tree(format!(r#"{{"pinnedSessionIds":[{}]}}"#, vec![r#""""#; 257].join(",")), TREE_LIMITS),
            tree(format!(r#"{{"query":"{long}"}}"#), TREE_LIMITS),
        ],
    )
    .await;
    let unknown = format!(r#"{{"workspaceId":"{UNKNOWN_WORKSPACE}"}}"#);
    let empty = answered(&host, APP, &format!("{VENDORS}ListSessionTree"), &unknown).await;
    assert_eq!(empty.0, "ok", "{empty:?}");
    assert!(empty.1.contains("\r\n{}\r\n"), "{empty:?}");
    for (service, method, request) in [(VENDORS, "ListSessionTree", r#"{"workspaceId":"w"}"#), (COMPOSER, "GetCommandMenu", "{}")] {
        assert_eq!(answered(&host, CLI, &format!("{service}{method}"), request).await.0, "ok", "{method}");
    }
    host.stop().await;
}

/// Every read of a session that is not there says so, and a cursor is not negative.
#[tokio::test(flavor = "multi_thread")]
async fn a_transcript_of_no_session_is_refused_by_every_read() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let read = |method, request: &str, code, message| row(TRANSCRIPT, method, request, code, message);
    let gone = |method, extra: &str| (TRANSCRIPT, method, format!(r#"{{"sessionId":"nobody"{extra}}}"#), "not_found", NO_TRANSCRIPT);
    all_are_refused(
        &host,
        APP,
        vec![
            gone("TranscriptPage", ""),
            gone("TranscriptItem", r#","itemId":"nobody""#),
            gone("TranscriptRows", ""),
            gone("TranscriptSubagents", ""),
            gone("TranscriptSubagentRows", r#","subagentItemId":"nobody""#),
            gone("TranscriptItemDetail", r#","itemId":"nobody""#),
            gone("ReadRemoteImage", r#","src":"https://example.com/a.png""#),
            read(
                "TranscriptPage",
                r#"{"sessionId":"nobody","beforeSequence":"-1"}"#,
                "invalid_argument",
                "transcript page cursor and limit must not be negative",
            ),
            read(
                "TranscriptRows",
                r#"{"sessionId":"nobody","beforeSequence":"-1"}"#,
                "invalid_argument",
                "transcript rows cursor and limit must not be negative",
            ),
            read("ReadRemoteImage", "{}", "invalid_argument", "a session and an image address are required"),
        ],
    )
    .await;
    // A topic that is not there is denied, as one the caller may not have is.
    for topic in ["transcript:nobody", "transcript-delta:nobody"] {
        let (code, _) = super::callers::subscribed(&host, Some(APP), topic).await.unwrap();
        assert_eq!(code, "permission_denied", "{topic}");
    }
    host.stop().await;
}

/// A `Hello` that cannot be served says why, with the versions the host speaks, and the
/// connection may say another.
#[tokio::test(flavor = "multi_thread")]
async fn a_hello_that_cannot_be_served_says_why_and_may_be_said_again() {
    let host = Host::start(Setup::default()).await;
    let hello = |kind: &str, versions: &str| format!(r#"{{"clientName":"t","clientKind":{kind},"supportedApiVersions":[{versions}]}}"#);
    let cli = r#""CLIENT_KIND_CLI""#;
    let kind_unknown = "client_kind is missing or unknown";
    let unsupported = "unsupported Host API version";
    let too_long = vec![r#""v1""#; 65].join(",");
    let named = format!(r#"{{"clientName":"{}","clientKind":{cli},"supportedApiVersions":["v1"]}}"#, "a".repeat(64 << 10));
    let rows = [
        (hello(r#""CLIENT_KIND_UNSPECIFIED""#, r#""v1""#), "invalid_argument", kind_unknown),
        (hello("99", r#""v1""#), "invalid_argument", kind_unknown),
        (hello(cli, r#""v9""#), "failed_precondition", unsupported),
        (hello(cli, ""), "failed_precondition", unsupported),
        (hello(cli, r#""one""#), "failed_precondition", unsupported),
        (hello(cli, &too_long), "invalid_argument", "supported_api_versions exceeds maximum length"),
        (named, "resource_exhausted", "request body size exceeds limit 65541"),
    ];
    for (request, code, message) in rows {
        let mut stream = super::callers::hello(&host, None).await;
        let answer = said(&mut stream, &request).await;
        let step = format!("{request:.90}: {answer}");
        assert_eq!(super::callers::code_in(&answer).as_deref(), Some(code), "{step}");
        assert!(answer.contains(&format!(r#""message":"{message}""#)), "{step}");
        // The ErrorDetail of code `unsupported_version` with the versions `v1`, as protobuf.
        if message == unsupported {
            assert!(answer.contains(r#""value":"ChN1bnN1cHBvcnRlZF92ZXJzaW9uEgJ2MQ""#), "{step}");
        }
        if code != "resource_exhausted" {
            let again = said(&mut stream, &hello(cli, r#""v1""#)).await;
            assert!(again.contains(r#""apiVersion":"v1""#), "after {step}: {again}");
        }
    }
    host.stop().await;
}

/// The answer to a `Hello` on a connection that stays open.
async fn said(stream: &mut UnixStream, request: &str) -> String {
    super::callers::send(stream, "fugue.host.v1.HostService/Hello", "application/json", "", request.as_bytes()).await;
    let mut seen = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if whole(&text) {
            return text;
        }
        let mut chunk = [0; 4096];
        let read = tokio::time::timeout(DEADLINE, stream.read(&mut chunk)).await.unwrap().unwrap();
        assert!(read > 0, "no answer: {text}");
        seen.extend_from_slice(&chunk[..read]);
    }
}

/// Whether `answer` is a head and all of the body it announces.
fn whole(answer: &str) -> bool {
    let Some((head, body)) = answer.split_once("\r\n\r\n") else {
        return false;
    };
    let length = head
        .to_ascii_lowercase()
        .split("content-length: ")
        .nth(1)
        .and_then(|rest| rest.split("\r\n").next().and_then(|length| length.trim().parse::<usize>().ok()));
    match length {
        Some(length) => body.len() >= length,
        None => body.ends_with("0\r\n\r\n"),
    }
}

/// The vault over its topic: what a subscriber is told of every change, and what is refused.
#[tokio::test(flavor = "multi_thread")]
async fn the_vault_tells_its_subscribers_of_every_change() {
    let service = "fugue.vault.v1.VaultService/";
    let secret = |text: &str| {
        use base64::Engine as _;
        format!(r#"{{"passphrase":"{}"}}"#, base64::engine::general_purpose::STANDARD.encode(text))
    };
    for keyring in [false, true] {
        let host = Host::start(Setup { keyring, ..Setup::default() }).await;
        let mut events = host.core.hub.subscribe("vault", None).await.unwrap();
        let state = |payload: &[u8]| serde_json::from_slice::<serde_json::Value>(payload).unwrap()["state"].clone();
        let (snapshot, _) = events.take_snapshot().unwrap();
        assert_eq!(state(&snapshot), if keyring { "locked" } else { "not_configured" });
        let mut told = || {
            let mut kinds = Vec::new();
            while let Some(Some(event)) = futures::FutureExt::now_or_never(events.next()) {
                kinds.push((event.kind, state(&event.payload)));
            }
            kinds
        };
        let call = async |method: &str, request: &str| answered(&host, APP, &format!("{service}{method}"), request).await;
        let changed = |to: &str| vec![("vault.changed", serde_json::Value::from(to))];
        let refused = |code: &str, message: &str| (code.to_owned(), message.to_owned());
        let wrong = if keyring {
            refused("permission_denied", "the vault passphrase or recovery key is invalid")
        } else {
            refused("failed_precondition", "the vault is not configured yet")
        };
        assert_eq!(call("Unlock", &secret("not-the-password")).await, wrong);
        assert_eq!(call("Unlock", "{}").await, refused("invalid_argument", "vault secret is required"));
        assert_eq!(told(), []);
        if keyring {
            assert_eq!(call("Unlock", &secret(PASSWORD)).await.0, "ok");
            assert_eq!(told(), changed("unlocked"));
        }
        assert_eq!(call("Lock", "{}").await.0, "ok");
        assert_eq!(told(), if keyring { changed("locked") } else { Vec::new() });
        assert_eq!(call("Lock", "{}").await.0, "ok");
        assert_eq!(told(), []);
        host.stop().await;
    }
}
