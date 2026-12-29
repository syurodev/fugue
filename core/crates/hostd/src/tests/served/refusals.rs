//! What the services refuse and in which words, over the socket: the codes and messages the Go
//! host answered, which its clients show.

use super::callers::answered;
use super::*;

const APP: &str = "CLIENT_KIND_APP";
const UNKNOWN_WORKSPACE: &str = "0190d6b2-0000-7000-8000-000000000999";

#[tokio::test(flavor = "multi_thread")]
async fn print_vendor() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let long = "x".repeat(257);
    let v = "fugue.vendors.v1.VendorService/";
    let c = "fugue.vendors.v1.ComposerService/";
    let t = "fugue.transcript.v1.TranscriptService/";
    let claude = r#""vendor":"VENDOR_CLAUDE","workspaceId":"w""#;
    let mut steps: Vec<(String, String)> = vec![
        (format!("{v}StartSession"), format!(r#"{{"commandId":"c1",{claude}}}"#)),
        (format!("{v}ProbeVendors"), "{}".into()),
        (format!("{v}Steer"), r#"{"commandId":"st0","sessionId":"nobody","text":"x"}"#.into()),
        (format!("{v}ListSessionTree"), r#"{"workspaceId":"w"}"#.into()),
        (format!("{c}GetComposerState"), r#"{"sessionId":"nobody"}"#.into()),
    ];
    for (p, b) in &steps {
        eprintln!("LOCKED {p} {b} => {:?}", answered(&host, APP, p, b).await);
    }
    let app = host.app().await;
    host.unlock(&app).await;
    steps = vec![
        (format!("{v}StartSession"), format!(r#"{{{claude}}}"#)),
        (format!("{v}StartSession"), r#"{"commandId":"c2","workspaceId":"w"}"#.into()),
        (format!("{v}StartSession"), r#"{"commandId":"c3","vendor":"VENDOR_CLAUDE","workspaceId":"no-such-workspace"}"#.into()),
        (format!("{v}Send"), r#"{"sessionId":"nobody","text":"x"}"#.into()),
        (format!("{v}Send"), r#"{"commandId":"s1","sessionId":"nobody","text":"x"}"#.into()),
        (format!("{v}Send"), r#"{"commandId":"s2","sessionId":"nobody"}"#.into()),
        (format!("{v}Interrupt"), r#"{"commandId":"i1","sessionId":"nobody"}"#.into()),
        (format!("{v}CloseSession"), r#"{"commandId":"x1","sessionId":"nobody"}"#.into()),
        (format!("{v}ResumeSession"), r#"{"commandId":"r1","sessionId":"nobody"}"#.into()),
        (format!("{v}ProbeVendors"), r#"{"vendors":["VENDOR_CLAUDE"],"refresh":true}"#.into()),
        (format!("{v}ProbeVendors"), r#"{"vendors":["VENDOR_UNSPECIFIED"]}"#.into()),
        (format!("{v}Steer"), r#"{"sessionId":"nobody","text":"x"}"#.into()),
        (format!("{v}Steer"), r#"{"commandId":"st1","sessionId":"nobody","text":"x"}"#.into()),
        (format!("{v}Steer"), r#"{"commandId":"st2","sessionId":"nobody"}"#.into()),
        (format!("{v}QueuePrompt"), r#"{"commandId":"q1","sessionId":"nobody","text":"x"}"#.into()),
        (format!("{v}CancelQueuedPrompts"), r#"{"commandId":"cq1","sessionId":"nobody"}"#.into()),
        (format!("{v}SetSessionMode"), r#"{"commandId":"m1","sessionId":"nobody","mode":"plan"}"#.into()),
        (format!("{v}SetSessionModel"), r#"{"commandId":"m2","sessionId":"nobody","model":"default"}"#.into()),
        (format!("{v}SetSessionEffort"), r#"{"commandId":"m3","sessionId":"nobody","effort":"low"}"#.into()),
        (format!("{v}GetContextUsage"), r#"{"sessionId":"nobody"}"#.into()),
        (format!("{v}GetSessionMcpStatus"), r#"{"sessionId":"nobody"}"#.into()),
        (format!("{v}StopSessionTask"), r#"{"commandId":"t1","sessionId":"nobody","taskId":"task-1"}"#.into()),
        (format!("{v}CancelSessionQueued"), r#"{"commandId":"c1","sessionId":"nobody"}"#.into()),
        (format!("{v}ReconnectSessionMcp"), r#"{"commandId":"r2","sessionId":"nobody"}"#.into()),
        (format!("{c}GetDraftComposer"), format!(r#"{{"workspaceId":"{long}"}}"#)),
        (format!("{c}GetDraftComposer"), format!(r#"{{"query":"{long}"}}"#)),
        (format!("{c}GetDraftComposer"), format!(r#"{{"choice":{{"model":"{long}"}}}}"#)),
        (format!("{c}GetDraftComposer"), format!(r#"{{"choice":{{"rootName":"{long}"}}}}"#)),
        (format!("{c}GetDraftComposer"), format!(r#"{{"workspaceId":"{UNKNOWN_WORKSPACE}"}}"#)),
        (format!("{c}GetCommandMenu"), format!(r#"{{"query":"{long}"}}"#)),
        (format!("{c}GetCommandMenu"), r#"{"sessionId":"nobody"}"#.into()),
        (format!("{c}GetComposerState"), "{}".into()),
        (format!("{c}GetComposerState"), format!(r#"{{"sessionId":"{long}"}}"#)),
        (format!("{c}GetComposerState"), r#"{"sessionId":"nobody"}"#.into()),
        (format!("{c}CheckAttachments"), format!(r#"{{"files":[{}]}}"#, vec![r#"{"name":"a.txt","mediaType":"text/plain","size":"1"}"#; 65].join(","))),
        (format!("{c}CheckAttachments"), format!(r#"{{"files":[{{"name":"{}","mediaType":"text/plain"}}]}}"#, "n".repeat(513))),
        (format!("{v}ListSessionTree"), "{}".into()),
        (format!("{v}ListSessionTree"), format!(r#"{{"pinnedSessionIds":[{}]}}"#, vec![r#""""#; 257].join(","))),
        (format!("{v}ListSessionTree"), format!(r#"{{"query":"{long}"}}"#)),
        (format!("{v}ListSessionTree"), format!(r#"{{"workspaceId":"{UNKNOWN_WORKSPACE}"}}"#)),
        (format!("{t}TranscriptPage"), r#"{"sessionId":"nobody"}"#.into()),
        (format!("{t}TranscriptPage"), r#"{"sessionId":"nobody","beforeSequence":"-1"}"#.into()),
        (format!("{t}TranscriptItem"), r#"{"sessionId":"nobody","itemId":"nobody"}"#.into()),
        (format!("{t}TranscriptRows"), r#"{"sessionId":"nobody"}"#.into()),
        (format!("{t}TranscriptRows"), r#"{"sessionId":"nobody","beforeSequence":"-1"}"#.into()),
        (format!("{t}TranscriptSubagents"), r#"{"sessionId":"nobody"}"#.into()),
        (format!("{t}TranscriptSubagentRows"), r#"{"sessionId":"nobody","subagentItemId":"nobody"}"#.into()),
        (format!("{t}TranscriptItemDetail"), r#"{"sessionId":"nobody","itemId":"nobody"}"#.into()),
        (format!("{t}ReadRemoteImage"), "{}".into()),
        (format!("{t}ReadRemoteImage"), r#"{"sessionId":"nobody","src":"https://example.com/a.png"}"#.into()),
    ];
    for (p, b) in &steps {
        let (code, message) = answered(&host, APP, p, b).await;
        eprintln!("OPEN {} {} => {code}: {}", p.split('/').nth(1).unwrap(), &b[..b.len().min(60)], &message[..message.len().min(150)]);
    }
    host.stop().await;
}
