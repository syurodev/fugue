//! The screen requests over the socket (the app watches and says no), and the neutral names of
//! the layer.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use fugue_uiactions::{Status, Target};
use fugue_vendorstore::Session;

use super::callers::{answered, envelope, hello, send};
use super::*;

const SERVICE: &str = "fugue.uiactions.v1.UiActionsService";
pub(super) const SESSION: &str = "session-abcd1234";

/// An unlocked host with a session of workspace `w1`.
pub(super) async fn host() -> Host {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let session = Session {
        id: SESSION.to_owned(),
        vendor: "claude".to_owned(),
        account_id: "default".to_owned(),
        role: "assistant".to_owned(),
        state: "ready".to_owned(),
        workspace_id: "w1".to_owned(),
        ..Session::default()
    };
    host.core.transcripts.records().create_session(session).await.unwrap();
    host
}

async fn open(host: &Host) -> Status {
    let ui = host.core.ui.get().unwrap();
    ui.service.open(SESSION, "secrets.list", Target::default(), None).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_watching_app_gets_the_request_until_it_goes_away() {
    let host = host().await;
    let ui = host.core.ui.get().unwrap();
    assert_eq!(open(&host).await, Status::NoWindow);
    let mut stream = hello(&host, Some("CLIENT_KIND_APP")).await;
    let request = envelope(r#"{"workspaceId":"w1","screens":["secrets.list"]}"#);
    send(&mut stream, &format!("{SERVICE}/Watch"), "application/connect+json", "", &request).await;
    // The head comes once the host has taken the watch.
    let head = whole::head(&mut stream).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert_eq!(open(&host).await, Status::Delivered);
    let event = whole::message(&mut stream).await;
    for part in [r#""screen":"secrets.list""#, r#""sessionLabel":"claude #1234""#, "UI_LOAD_AUTO", r#""expiresAt""#] {
        assert!(event.contains(part), "{part}: {event}");
    }
    drop(stream);
    until("the window was not dropped", || ui.watching() == 0).await;
    assert_eq!(open(&host).await, Status::NoWindow);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_alone_mutes_a_screen_and_a_watch_names_its_workspace() {
    let host = host().await;
    let mute = format!("{SERVICE}/MuteUISession");
    let request = format!(r#"{{"sessionId":"{SESSION}","screen":"secrets.list"}}"#);
    let (code, words) = answered(&host, "CLIENT_KIND_CLI", &mute, &request).await;
    assert_eq!((code.as_str(), words.as_str()), ("permission_denied", "only the app client may use the screen requests"));
    assert_eq!(open(&host).await, Status::NoWindow);
    assert_eq!(answered(&host, "CLIENT_KIND_APP", &mute, &request).await.0, "ok");
    assert_eq!(open(&host).await, Status::Declined);
    let mut stream = hello(&host, Some("CLIENT_KIND_APP")).await;
    send(&mut stream, &format!("{SERVICE}/Watch"), "application/connect+json", "", &envelope("{}")).await;
    let refused = whole::first_message(&mut stream).await;
    assert!(refused.contains(r#""code":"invalid_argument""#), "{refused}");
    host.stop().await;
}

/// The words of a source text: at every other character and at the joints of camel case.
fn words(text: &str) -> HashSet<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut words = HashSet::new();
    let mut word = String::new();
    for (at, &c) in chars.iter().enumerate() {
        let before = at.checked_sub(1).map(|at| chars[at]);
        let after = chars.get(at + 1);
        let joint =
            c.is_uppercase() && before.is_some_and(|b| b.is_lowercase() || (b.is_uppercase() && after.is_some_and(|a| a.is_lowercase())));
        if joint || !c.is_alphanumeric() {
            words.insert(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
    }
    words.insert(word);
    words
}

/// Every Rust file under `dir`, but the tests of the host, which drive real screens.
fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_layer_names_no_module() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let registered = host.core.ui.get().unwrap().service.list(None).unwrap();
    let mut modules: Vec<String> = registered.iter().map(|listed| listed.module.to_owned()).collect();
    assert!(modules.len() >= 2, "{modules:?}");
    host.stop().await;
    let hostd = Path::new(env!("CARGO_MANIFEST_DIR"));
    let services = hostd.join("src/services");
    // What the layer itself is built of. Every other folder is a module of the app.
    let beneath = ["interaction", "sessiontools", "transcript", "ui", "vendor", "workspace"];
    for entry in fs::read_dir(&services).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() && !beneath.contains(&name.as_str()) {
            modules.push(name);
        }
    }
    let mut files = Vec::new();
    rust_files(&hostd.parent().unwrap().join("uiactions/src"), &mut files);
    rust_files(&services.join("ui"), &mut files);
    files.retain(|path| !path.starts_with(services.join("ui/tests")));
    files.push(services.join("sessiontools/ui_tools.rs"));
    files.push(services.join("sessiontools/ui_request.rs"));
    let root = hostd.ancestors().nth(3).unwrap();
    files.push(root.join("proto/fugue/uiactions/v1/uiactions.proto"));
    assert!(files.len() > 20, "{files:?}");
    let mut named = Vec::new();
    for file in &files {
        let words = words(&fs::read_to_string(file).unwrap());
        named.extend(modules.iter().filter(|module| words.contains(*module)).map(|module| format!("{module}: {}", file.display())));
    }
    assert!(named.is_empty(), "the layer names a module: {named:#?}");
}
