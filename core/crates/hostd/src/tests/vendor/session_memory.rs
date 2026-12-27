//! The memory tools of a session, called as the server calls them. A call is a future the test polls.

use std::future::Future;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use fugue_approvalcard::{build_card, View};
use fugue_interaction::Ticket;
use fugue_memory::{AddInput, Author, Entry, Kind, ListFilter, Memory, Provenance, UpdateInput};
use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{ErrorCode, RpcResult};
use serde_json::{json, Value};

use super::approvals::reply;
use super::session_fakes::memory_of;
use super::session_tools::{started, Served, PID};
use super::*;

pub(super) const WRITE: &str = "fugue_memory_write";
pub(super) const DENIED: &str = "the user did not allow this call";
pub(super) const WITHDRAWN: &str = "the approval was withdrawn before the user answered";
/// What an entry says, which no log may hold.
pub(super) const MARKER: &str = "zebra-crossing-rule";

pub(super) type Call<'a> = Pin<Box<dyn Future<Output = RpcResult<pb::CallToolResponse>> + Send + 'a>>;

pub(super) struct Rig {
    pub(super) host: Host,
    pub(super) served: Served,
    pub(super) memory: Memory,
    pub(super) session: String,
}

pub(super) fn add(label: &str) -> Value {
    json!({"op": "add", "kind": "note", "label": label, "summary": format!("about {label}"), "body": MARKER})
}

pub(super) fn update(entry: &Entry, summary: &str) -> Value {
    json!({"op": "update", "id": entry.id, "revision": entry.revision, "kind": "note", "label": entry.label, "summary": summary})
}

pub(super) fn text_of(answer: &pb::CallToolResponse) -> (&str, bool) {
    (&answer.text, answer.is_error)
}

impl Rig {
    pub(super) async fn open() -> Self {
        let host = Host::asking().await;
        let served = Served::over(&host);
        Self::over(host, served).await
    }

    pub(super) async fn over(host: Host, served: Served) -> Self {
        let (session, token) = started(&host, "start-1", PID).await;
        served.attach(1, &token, Some(PID)).await.unwrap();
        let memory = memory_of(&host.data);
        Self { host, served, memory, session }
    }

    /// The default mode of a session runs a write without asking; this one asks.
    pub(super) async fn asking() -> Self {
        let rig = Self::open().await;
        rig.mode("ask").await;
        rig
    }

    pub(super) async fn mode(&self, mode: &str) {
        let records = self.host.transcripts.records();
        let revision = records.snapshot(&self.session).await.unwrap().policy_revision;
        records.update_policy(&self.session, revision, mode).await.unwrap();
    }

    pub(super) fn call(&self, conn: u64, name: &str, arguments: impl Into<Vec<u8>>) -> Call<'_> {
        let ctx = self.served.connection(conn, Some(PID));
        let request = pb::CallToolRequest { name: name.to_owned(), arguments: arguments.into(), ..Default::default() };
        Box::pin(self.served.tools.call_tool(ctx, request))
    }

    pub(super) fn write(&self, arguments: &Value) -> Call<'_> {
        self.call(1, WRITE, arguments.to_string())
    }

    /// What `call` answers with nobody asked anew: another card, or no end, fails the test.
    pub(super) async fn uncarded(&self, mut call: Call<'_>) -> RpcResult<pb::CallToolResponse> {
        let before = self.cards().len();
        let answered = async {
            loop {
                if let Poll::Ready(answer) = futures::poll!(call.as_mut()) {
                    return answer;
                }
                assert!(self.cards().len() <= before, "a card was opened");
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), answered).await.unwrap()
    }

    /// A write that needs no card.
    pub(super) async fn run(&self, arguments: &Value) -> pb::CallToolResponse {
        let answer = self.uncarded(self.write(arguments)).await.unwrap();
        assert!(self.cards().is_empty(), "a card was left open");
        answer
    }

    pub(super) fn cards(&self) -> Vec<Ticket> {
        self.served.approvals.pending()
    }

    /// Polls `call` until the user is asked about the session `session`.
    pub(super) async fn card_for(&self, call: &mut Call<'_>, session: &str) -> Ticket {
        let mut topic = self.host.hub.subscribe("interaction", None).await.unwrap();
        loop {
            if let Poll::Ready(answer) = futures::poll!(call.as_mut()) {
                panic!("answered without a card: {answer:?}; log={}", self.host.log());
            }
            if let Some(ticket) = self.cards().into_iter().find(|ticket| ticket.request.binding.session_id == session) {
                return ticket;
            }
            // The call waits for the store on threads of its own.
            tokio::select! {
                _ = topic.next() => {}
                () = tokio::task::yield_now() => {}
            }
        }
    }

    pub(super) async fn card(&self, call: &mut Call<'_>) -> Ticket {
        self.card_for(call, &self.session).await
    }

    pub(super) async fn answer(&self, ticket: &Ticket, outcome: &str) -> Result<(), Code> {
        let answered = self.served.approvals.answer(reply(ticket, &format!("{}-{outcome}", ticket.request_id), outcome, "")).await;
        answered.map_err(|err| err.code())
    }

    /// Writes with a card that is answered `outcome`.
    pub(super) async fn asked(&self, arguments: &Value, outcome: &str) -> pb::CallToolResponse {
        let mut call = self.write(arguments);
        let ticket = self.card(&mut call).await;
        self.answer(&ticket, outcome).await.unwrap();
        call.await.unwrap()
    }

    pub(super) fn filter(&self) -> ListFilter {
        ListFilter { workspace_id: self.host.data.workspace.clone(), ..ListFilter::default() }
    }

    pub(super) async fn entries(&self) -> Vec<Entry> {
        self.memory.list(self.filter()).await.unwrap()
    }

    pub(super) async fn labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = self.entries().await.into_iter().map(|entry| entry.label).collect();
        labels.sort();
        labels
    }

    /// An entry of the user's own.
    pub(super) async fn seed(&self, label: &str, summary: &str) -> Entry {
        let input = AddInput {
            workspace_id: self.host.data.workspace.clone(),
            kind: Some(Kind::Note),
            label: label.to_owned(),
            summary: summary.to_owned(),
            body: MARKER.to_owned(),
            keywords: Vec::new(),
            anchors: Vec::new(),
            author: Author::User,
            provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
        };
        self.memory.add(input).await.unwrap()
    }

    /// The card is closed, nothing was written, a late answer is refused and grants nothing.
    pub(super) async fn ended(&self, ticket: &Ticket) {
        assert!(self.cards().is_empty(), "the card was left open");
        let late = self.answer(ticket, "allowed_session").await;
        assert!(matches!(late, Err(Code::InteractionNotFound | Code::InteractionAlreadyAnswered | Code::FailedPrecondition)), "{late:?}");
        assert!(self.labels().await.is_empty(), "something was written");
    }

    pub(super) async fn stop(self) {
        assert!(!self.host.log().contains(MARKER), "the log holds what an entry says");
        let Self { host, served, memory, .. } = self;
        drop((served, memory));
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tools_read_and_write_the_workspace_of_the_session() {
    let rig = Rig::open().await;
    let written = rig.run(&add("first")).await;
    assert!(!written.is_error && written.text.contains("revision=1 verified=false author=agent"), "{}", written.text);
    let entry = rig.entries().await.remove(0);
    assert_eq!(entry.workspace_id, rig.host.data.workspace);
    let by = &entry.provenance;
    assert_eq!((by.principal.as_str(), by.session_id.as_str(), by.role.as_str()), ("session", rig.session.as_str(), "assistant"));
    for (name, arguments) in [
        ("fugue_memory_overview", String::new()),
        ("fugue_memory_search", json!({"query": "about"}).to_string()),
        ("fugue_memory_get", json!({"id": entry.id}).to_string()),
    ] {
        let read = rig.uncarded(rig.call(1, name, arguments)).await.unwrap();
        assert!(!read.is_error && read.text.contains("first") && read.text.contains("⟪untrusted "), "{name}: {}", read.text);
    }
    let instructions = rig.served.tools.instructions(rig.served.connection(1, Some(PID))).await.unwrap().instructions;
    assert!(instructions.starts_with(&fugue_memory::instructions_preamble()) && instructions.contains("first"), "{instructions}");
    assert!(instructions.contains("⟪untrusted ") && instructions.len() <= 10 << 10, "{instructions}");
    let missing = rig.uncarded(rig.call(1, "fugue_memory_get", json!({"id": "none"}).to_string())).await.unwrap();
    assert_eq!(text_of(&missing), ("workspace memory entry not found", true));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn arguments_the_tools_refuse_open_no_card() {
    let rig = Rig::asking().await;
    let cases: [(Vec<u8>, &str); 7] = [
        (json!({"op": "add", "body": "x".repeat(33 << 10)}).to_string().into_bytes(), "the tool arguments are too large"),
        (b"{".to_vec(), "the tool arguments are not valid JSON"),
        (b"\xff".to_vec(), "the tool arguments are not valid JSON"),
        // A write by position, which the store would read and a card would show nothing of.
        (br#"["add",null,null,"note","l","s",null,null,null,null,null]"#.to_vec(), "the tool arguments are not valid"),
        (br#"{"op":"add","workspace_id":"other"}"#.to_vec(), "the tool arguments are not valid"),
        (br#"{"op":"add","op":"invalidate"}"#.to_vec(), "the tool arguments are not valid"),
        (br#"{"op":"restore"}"#.to_vec(), "the tool arguments are not valid"),
    ];
    for (arguments, message) in cases {
        let refused = rig.uncarded(rig.call(1, WRITE, arguments)).await.unwrap_err();
        assert_eq!((refused.code(), refused.message()), (ErrorCode::InvalidArgument, message));
    }
    assert!(rig.cards().is_empty() && rig.labels().await.is_empty());
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_approval_mode_decides_a_write_and_never_a_read() {
    let rig = Rig::open().await;
    // A new session is in `auto`.
    assert!(!rig.run(&add("auto")).await.is_error);
    rig.mode("full").await;
    assert!(!rig.run(&add("full")).await.is_error);
    rig.mode("plan").await;
    assert_eq!(text_of(&rig.run(&add("plan")).await), ("refused by the session policy: plan_mode", true));
    assert!(!rig.uncarded(rig.call(1, "fugue_memory_overview", "")).await.unwrap().is_error);
    rig.mode("ask").await;
    assert_eq!(text_of(&rig.asked(&add("asked"), "denied").await), (DENIED, true));
    assert_eq!(rig.labels().await, ["auto", "full"]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_card_of_a_write_shows_what_is_written_and_what_it_changes() {
    let rig = Rig::asking().await;
    let entry = rig.seed("kept", "the old summary").await;
    let change = update(&entry, "the new summary");
    let mut call = rig.write(&change);
    let ticket = rig.card(&mut call).await;
    let request = &ticket.request;
    assert_eq!((request.summary.as_str(), request.risk.as_str()), ("Write workspace memory entry", "write"));
    let label = "Add, change and invalidate workspace memory entries in this session, verified ones included";
    assert_eq!(request.grant_scope_label, label);
    assert_eq!(ticket.offered().iter().map(|o| o.as_str()).collect::<Vec<_>>(), ["allowed_once", "allowed_session", "denied"]);
    assert_eq!(request.binding.tool_name, WRITE);
    let shown: Value = serde_json::from_str(&request.detail).unwrap();
    let current = json!({"kind": "note", "label": "kept", "summary": "the old summary", "body": MARKER, "keywords": [], "anchors": [],
        "verified": true, "validity": "valid"});
    // What the update leaves out goes, and the card says so.
    let mut whole = change.as_object().unwrap().clone();
    for (name, value) in [("current", current), ("becomes", json!({"verified": false, "validity": "valid"})), ("removed", json!(["body"]))]
    {
        whole.insert(name.to_owned(), value);
    }
    for name in ["keywords", "anchors"] {
        whole.insert(name.to_owned(), json!([]));
    }
    whole.insert("body".to_owned(), json!(""));
    assert_eq!(shown, Value::Object(whole));
    let card = build_card(&View::of(&ticket));
    // The grant reaches verified entries too: allowing once stays the loud button.
    let buttons: Vec<_> = card.actions.iter().map(|a| (a.id.as_str(), a.emphasis)).collect();
    assert_eq!(buttons, [("allow_once", "primary"), ("allow_session", "bordered"), ("deny", "danger")]);
    assert!(card.preview.text.contains("the new summary") && card.preview.text.contains("the old summary"), "{}", card.preview.text);
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert!(!call.await.unwrap().is_error);
    assert_eq!(rig.entries().await[0].summary, "the new summary");

    // An invalidation names what it takes away.
    let entry = rig.entries().await.remove(0);
    // The store ignores an invalidation's summary, so the card does not show it.
    let take = json!({"op": "invalidate", "id": entry.id, "revision": entry.revision, "reason": "wrong", "summary": "ignored"});
    let mut call = rig.write(&take);
    let ticket = rig.card(&mut call).await;
    let detail = &ticket.request.detail;
    assert!(detail.contains("the new summary") && detail.contains("wrong") && !detail.contains("ignored"), "{detail}");
    let becomes = |detail: &str| serde_json::from_str::<Value>(detail).unwrap()["becomes"].clone();
    assert_eq!(becomes(detail), json!({"verified": false, "validity": "invalid"}));
    drop(call);
    let mut superseding = take.clone();
    superseding["superseded_by"] = json!("another");
    let mut call = rig.write(&superseding);
    let ticket = rig.card(&mut call).await;
    assert_eq!(becomes(&ticket.request.detail), json!({"verified": false, "validity": "superseded"}));
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert!(!call.await.unwrap().is_error);
    assert_eq!(rig.entries().await[0].validity.as_str(), "superseded");
    rig.stop().await;
}

/// What a write may be at most, of the character a card writes longest.
#[tokio::test(flavor = "multi_thread")]
async fn the_largest_write_is_shown_in_full() {
    let rig = Rig::asking().await;
    // The store takes 8 KiB of body and 4 KiB of a path: the rest of the 32 KiB is in paths.
    let mut write = add("large");
    write["kind"] = json!("fact");
    write["body"] = json!("\u{7f}".repeat(8 << 10));
    let mut paths = 0;
    while write.to_string().len() + (4 << 10) + 64 <= 32 << 10 {
        paths += 1;
        let anchor = json!({"root_name": "repo", "rel_path": "\u{7f}".repeat(4 << 10)});
        write["anchors"] = json!(vec![anchor; paths]);
    }
    let mut call = rig.write(&write);
    let ticket = rig.card(&mut call).await;
    let preview = build_card(&View::of(&ticket)).preview;
    assert!(preview.has_hidden_characters && !preview.full_input_truncated && !preview.full_input_omitted);
    assert_eq!(preview.full_input.matches(r"\u{7F}").count(), (8 << 10) + paths * (4 << 10));
    drop(call);
    rig.ended(&ticket).await;
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_protected_value_is_neither_written_nor_shown() {
    let rig = Rig::asking().await;
    let escaped = SECRET.replace('-', "\\u002d");
    let plain = json!({"op": "add", "kind": "note", "label": "a", "summary": "s", "keywords": [SECRET]}).to_string();
    let hidden = format!(r#"{{"op":"add","kind":"note","label":"a","summary":"{escaped}"}}"#);
    // Two only: a third would close the writes of the run.
    for (mode, arguments) in [("ask", plain), ("full", hidden)] {
        rig.mode(mode).await;
        let refused = rig.uncarded(rig.call(1, WRITE, arguments)).await.unwrap();
        assert_eq!(text_of(&refused), ("the memory entry holds a protected value", true), "{mode}");
    }
    assert!(rig.cards().is_empty() && rig.labels().await.is_empty());

    // An entry that holds one already is masked wherever it leaves the host.
    let entry = rig.seed("old", &format!("use {SECRET}")).await;
    let read = rig.uncarded(rig.call(1, "fugue_memory_get", json!({"id": entry.id}).to_string())).await.unwrap();
    let told = rig.served.tools.instructions(rig.served.connection(1, Some(PID))).await.unwrap().instructions;
    for text in [&read.text, &told] {
        assert!(text.contains("use [secret:") && !text.contains(SECRET), "{text}");
    }
    rig.mode("ask").await;
    let change = update(&entry, "plain");
    let mut call = rig.write(&change);
    let ticket = rig.card(&mut call).await;
    assert!(ticket.request.detail.contains("use [secret:") && !ticket.request.detail.contains(SECRET), "{}", ticket.request.detail);
    drop(call);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_of_another_revision_is_refused_before_and_after_the_card() {
    let rig = Rig::asking().await;
    let entry = rig.seed("kept", "first").await;
    let stale = json!({"op": "update", "id": entry.id, "revision": 7, "kind": "note", "label": "kept", "summary": "mine"});
    assert_eq!(text_of(&rig.run(&stale).await), ("memory entry revision conflict", true));
    let unknown = json!({"op": "invalidate", "id": "none", "revision": 1, "reason": "gone"});
    assert_eq!(text_of(&rig.run(&unknown).await), ("workspace memory entry not found", true));

    // Changed while the card was open: the approval was for the entry as it was shown.
    let change = update(&entry, "mine");
    let mut call = rig.write(&change);
    let ticket = rig.card(&mut call).await;
    let theirs = AddInput {
        workspace_id: entry.workspace_id.clone(),
        kind: Some(Kind::Note),
        label: "kept".to_owned(),
        summary: "theirs".to_owned(),
        body: String::new(),
        keywords: Vec::new(),
        anchors: Vec::new(),
        author: Author::User,
        provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
    };
    rig.memory.update(UpdateInput { id: entry.id.clone(), expected_revision: entry.revision, content: theirs }).await.unwrap();
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert_eq!(text_of(&call.await.unwrap()), ("memory entry revision conflict", true));
    assert_eq!(rig.entries().await[0].summary, "theirs");
    rig.stop().await;
}
