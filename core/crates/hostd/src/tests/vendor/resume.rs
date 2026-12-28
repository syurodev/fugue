//! Resume after a crash of the host, by what can be confirmed about the old process tree.

#![allow(clippy::disallowed_methods)]

use fugue_platform::errcode::Code;
#[cfg(target_os = "linux")]
use fugue_proto::generated::fugue::vendors::v1 as pb;
#[cfg(target_os = "linux")]
use fugue_vendor_contract::composer;
use fugue_vendorstore::Session;
#[cfg(target_os = "linux")]
use fugue_vendorstore::{Event, Item as StoreItem, ItemMetadata};

use super::*;

/// No process and no group has it, so nothing can be signalled.
const NO_PID: i64 = 2_147_483_600;

/// A session an earlier host left running, with what it recorded of the process.
async fn left_behind(data: &Data, id: &str, token: &str, scope_unit: &str) {
    recorded(data, id, NO_PID, token, scope_unit).await;
}

async fn recorded(data: &Data, id: &str, pid: i64, token: &str, scope_unit: &str) {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let records = VendorStore::new(Arc::clone(&data.store), data.vault.clone(), clock, Arc::new(OsRandom), Config::default()).unwrap();
    let session = Session {
        id: id.to_owned(),
        vendor: "claude".to_owned(),
        account_id: "default".to_owned(),
        role: "assistant".to_owned(),
        state: "starting".to_owned(),
        workspace_id: data.workspace.clone(),
        workspace_root: "repo".to_owned(),
        resume_handle: HANDLE.to_owned(),
        process_pid: pid,
        process_start_token: token.to_owned(),
        process_scope_unit: scope_unit.to_owned(),
        ..Session::default()
    };
    records.create_session(session).await.unwrap();
}

#[cfg(target_os = "linux")]
fn this_boot() -> String {
    format!("{}:1", fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap().trim())
}

fn earlier_boot() -> &'static str {
    "00000000-0000-0000-0000-000000000000:1"
}

async fn resume(host: &Host, command: &str, session: &str) -> Result<view::View, failure::Failed> {
    let target = ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() };
    host.service.resume_command(command, session, target).await
}

#[cfg(target_os = "linux")]
async fn warned(host: &Host, session: &str) -> bool {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    items.iter().any(|item| item.kind == "notice" && item.metadata.code == "resume_leftover")
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_tree_confirmed_gone_resumes_without_a_warning() {
    let data = Data::new().await;
    left_behind(&data, "s-gone", earlier_boot(), "").await;
    let host = Host::over(data, Arc::default()).await;
    assert_eq!(resume(&host, "resume-1", "s-gone").await.unwrap().state, "ready");
    assert!(!warned(&host, "s-gone").await);
    assert_eq!(host.vendor.specs.lock().unwrap().last().unwrap().resume_session_id, HANDLE);
    host.stop().await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_leader_confirmed_gone_is_for_the_user_alone_and_with_a_warning() {
    let data = Data::new().await;
    left_behind(&data, "s-leader", &this_boot(), "").await;
    let host = Host::over(data, Arc::default()).await;
    let listed = host.service.list().await.unwrap().0;
    assert!(listed.iter().any(|view| view.session_id == "s-leader" && view.resumable && view.resume_block.is_empty()));
    // The composer offers no Send, and says what does help.
    let state = host.service.composer_state(&super::composer::Check::default(), "s-leader", None).await.unwrap();
    assert!(!state.send_resumes && state.session.resumable, "{state:?}");
    assert!(state.enter_action == pb::ComposerAction::COMPOSER_ACTION_BLOCKED, "{state:?}");
    assert_eq!(state.blocked_reason, composer::RESUME_ONLY_LOCKED);
    assert_eq!((state.banner.needs_banner, state.banner.next.as_str()), (true, composer::RESUME_ONLY_NEXT));
    // A message does not start it by itself.
    let refused = host.send("send-1", "s-leader", "hello").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::RESUME_REQUIRED));
    assert!(host.vendor.specs.lock().unwrap().is_empty());
    assert_eq!(resume(&host, "resume-1", "s-leader").await.unwrap().state, "ready");
    assert!(warned(&host, "s-leader").await);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_not_confirmed_gone_is_refused() {
    let data = Data::new().await;
    // A scope that cannot be a unit of ours: nothing is read as gone and nothing is signalled.
    left_behind(&data, "s-unknown", earlier_boot(), "not a unit").await;
    let host = Host::over(data, Arc::default()).await;
    let listed = host.service.list().await.unwrap().0;
    assert!(listed.iter().any(|view| view.session_id == "s-unknown" && !view.resumable && view.resume_block == "stop_unproved"));
    let refused = resume(&host, "resume-1", "s-unknown").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::RESUME_UNPROVED));
    assert!(host.vendor.specs.lock().unwrap().is_empty());
    host.stop().await;
}

/// A leader in a group of its own and a command it started there. The command reads a pipe only
/// the test holds, so it ends with the test however the test ends.
#[cfg(target_os = "linux")]
struct Leftover {
    leader: std::process::Child,
    token: String,
    command: i32,
    _input: std::process::ChildStdin,
}

#[cfg(target_os = "linux")]
impl Leftover {
    fn start() -> Self {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let script = "exec 3<&0; cat <&3 2>/dev/null & echo $!; wait";
        let mut leader =
            Command::new("sh").args(["-c", script]).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut input = leader.stdin.take().unwrap();
        let mut output = BufReader::new(leader.stdout.take().unwrap());
        let (mut line, mut echoed) = (String::new(), String::new());
        output.read_line(&mut line).unwrap();
        // The pid is printed before the command may be `cat`: only `cat` itself echoes.
        input.write_all(b"ready\n").unwrap();
        output.read_line(&mut echoed).unwrap();
        assert_eq!(echoed, "ready\n");
        let stat = fs::read_to_string(format!("/proc/{}/stat", leader.id())).unwrap();
        let start = stat.rsplit_once(')').unwrap().1.split_whitespace().nth(19).unwrap();
        let token = format!("{}:{start}", this_boot().rsplit_once(':').unwrap().0);
        Self { token, command: line.trim().parse().unwrap(), _input: input, leader }
    }

    /// Ends the leader, which this test spawned, and collects it.
    fn leader_dies(&mut self) {
        self.leader.kill().unwrap();
        self.leader.wait().unwrap();
    }
}

/// FUG-655: the host was killed, the vendor ended, its command runs on in the vendor's group.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn what_a_vendor_left_in_its_group_is_not_a_client_after_a_restart() {
    let data = Data::new().await;
    let mut left = Leftover::start();
    recorded(&data, "s-left", i64::from(left.leader.id()), &left.token, "").await;
    left.leader_dies();
    let host = Host::over(data, Arc::default()).await;
    assert!(host.service.owns_peer(left.command).await.unwrap(), "the leftover command may connect");
    assert!(!host.service.owns_peer(i32::try_from(std::process::id()).unwrap()).await.unwrap());
    // Nothing of it was signalled, and the session stays held back. It sleeps, or is on its way
    // back to its read.
    let stat = fs::read_to_string(format!("/proc/{}/stat", left.command)).unwrap();
    assert!(stat.contains("(cat) S") || stat.contains("(cat) R"), "{stat}");
    let refused = resume(&host, "resume-1", "s-left").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::RESUME_UNPROVED));
    host.stop().await;
}

/// A command and a subagent's run, stored as running.
#[cfg(target_os = "linux")]
async fn left_running(data: &Data, session: &str) {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let records = VendorStore::new(Arc::clone(&data.store), data.vault.clone(), clock, Arc::new(OsRandom), Config::default()).unwrap();
    let running = |id: &str, kind: &str, task: &str| {
        let mut event = Event::new("TranscriptItemRecorded");
        let metadata = ItemMetadata { status: "running".to_owned(), task_id: task.to_owned(), ..Default::default() };
        event.item = Some(StoreItem {
            metadata,
            id: id.to_owned(),
            turn_id: "turn-1".to_owned(),
            kind: kind.to_owned(),
            revision: 0,
            content: None,
            raw: None,
        });
        event
    };
    let mut turn = Event::new("VendorTurnStarted");
    turn.turn_id = "turn-1".to_owned();
    let last = records.snapshot(session).await.unwrap().last_sequence;
    let events = vec![turn, running("call", "tool_call", ""), running("run", "subagent", "task")];
    records.append_batch(session, last, events).await.unwrap();
}

#[cfg(target_os = "linux")]
async fn last_activity(data: &Data, session: &str) -> String {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let records = VendorStore::new(Arc::clone(&data.store), data.vault.clone(), clock, Arc::new(OsRandom), Config::default()).unwrap();
    records.snapshot(session).await.unwrap().updated_at
}

#[cfg(target_os = "linux")]
async fn running_statuses(host: &Host, session: &str) -> Vec<String> {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    items.into_iter().filter(|item| item.kind != "notice").map(|item| item.metadata.status).collect()
}

/// What a crashed host left running is settled as the next one starts, where the old process tree
/// is confirmed gone, and nowhere else.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_start_settles_what_a_confirmed_gone_process_left_running() {
    let data = Data::new().await;
    left_behind(&data, "s-gone", earlier_boot(), "").await;
    left_behind(&data, "s-leader", &this_boot(), "").await;
    left_behind(&data, "s-unknown", earlier_boot(), "not a unit").await;
    for session in ["s-gone", "s-leader", "s-unknown"] {
        left_running(&data, session).await;
    }
    let mut before = Vec::new();
    for session in ["s-gone", "s-leader", "s-unknown"] {
        before.push((session, last_activity(&data, session).await));
    }
    let host = Host::over(data, Arc::default()).await;
    // What the start found and wrote is no activity of a session.
    for (session, at) in before {
        assert_eq!(host.transcripts.records().snapshot(session).await.unwrap().updated_at, at, "{session}");
    }
    assert_eq!(running_statuses(&host, "s-gone").await, ["unknown", "unknown"]);
    for doubted in ["s-leader", "s-unknown"] {
        assert_eq!(running_statuses(&host, doubted).await, ["running", "running"], "{doubted}");
    }
    // The next start finds nothing to write.
    let last = host.journal("s-gone").await.len();
    let host = host.restart().await;
    assert_eq!(host.journal("s-gone").await.len(), last);
    host.stop().await;
}
