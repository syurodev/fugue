//! The way of a vendor's request to the user and back. Every error, loss or unexpected outcome is a
//! refusal, and the vendor is never left waiting. The port of `session_claude_relay.go`, without
//! its replay of an earlier decision: a request that ended and is asked again is asked anew.

use std::collections::BTreeMap;
use std::sync::Arc;

use fugue_interaction::{vendor_operation_key, Binding, Choice, Kind, Outcome, Question, Spec, Ticket};
use fugue_platform::redact::Secret;
use fugue_vendor_contract::{session_closed, Admit, Decision, QuestionItem, QuestionOption, ServerRequest, ServerRequestKind, Session};
use serde::Serialize;
use tokio::sync::oneshot;

use super::super::vendor::{go_json, AnswerGate, Asking, Decided, RequestRelay};
use super::Approvals;
use crate::config::LogLevel;

/// The tools of the CLI itself, the only ones a log line names (CLI 2.1).
const CLI_TOOLS: &str = "Agent AskUserQuestion Bash BashOutput CronCreate CronDelete CronList Edit EnterPlanMode \
    EnterWorktree ExitPlanMode ExitWorktree Glob Grep KillBash KillShell LS LSP ListAgents ListMcpResourcesTool Monitor \
    MultiEdit NotebookEdit NotebookRead PushNotification Read ReadMcpResourceDirTool ReadMcpResourceTool RemoteTrigger \
    ScheduleWakeup SendMessage Skill SlashCommand Task TaskCreate TaskGet TaskList TaskOutput TaskStop TaskUpdate \
    TodoRead TodoWrite ToolSearch WebFetch WebSearch Write";
const CAN_USE_TOOL: &str = "can_use_tool";
/// The option ids the Claude adapter puts on a permission request. Only these two allow.
const ALLOW: &str = "allow";
const ALLOW_SESSION: &str = "allow_session";
const DENY: &str = "deny";

/// One open request of a vendor and where its answer goes.
struct Asked {
    session_id: String,
    turn_id: String,
    /// Fugue's id of the request.
    request_id: String,
    operation_id: String,
    /// The vendor's id of the request.
    vendor_id: String,
    method: String,
    /// The tool, when a log line may name it.
    tool: Option<String>,
    kind: ServerRequestKind,
    /// The ids of the questions whose answers are secret.
    secret: Vec<String>,
    session: Arc<dyn Session>,
    gate: Arc<dyn AnswerGate>,
}

/// What the user decided, in the vendor's terms and in the journal's.
struct Reply {
    decision: Decision,
    label: String,
    note: String,
}

/// The sealed body of the decision in the journal. It never holds the answer of a secret question.
#[derive(Serialize)]
struct Body<'a> {
    operation_id: &'a str,
    method: &'a str,
    request_id: &'a str,
    decision: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    note: &'a str,
    /// What a grant for the session covers, as the card said it.
    #[serde(skip_serializing_if = "str::is_empty")]
    grant: &'a str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    answers: BTreeMap<&'a str, &'a Vec<String>>,
}

/// The answer of a request that got no decision: the vendor gets a fixed error.
fn failed() -> Decision {
    Decision { failed: true, ..Decision::default() }
}

fn refuse(session: Arc<dyn Session>, vendor_id: String) {
    tokio::spawn(async move {
        // A request the vendor withdrew meanwhile needs no answer; nothing else can fail that
        // this host could repair.
        let _ = session.resolve(&vendor_id, failed(), Box::new(|| true)).await;
    });
}

/// The tool a request is about, as a log line may name it: one of the CLI's own. Any other name is
/// chosen by someone else, an MCP server for one, and a summary that is no tool's name is text of the
/// request.
fn logged_tool(request: &ServerRequest) -> Option<String> {
    if request.method != CAN_USE_TOOL {
        return None;
    }
    // The one tool whose request is a question.
    if request.kind == ServerRequestKind::Question {
        return Some("AskUserQuestion".to_owned());
    }
    CLI_TOOLS.split_whitespace().find(|tool| *tool == request.summary).map(str::to_owned)
}

/// The part of a log line that says what was asked.
fn asked_words(method: &str, tool: Option<&str>) -> String {
    match tool {
        Some(tool) => format!("method={method} tool_name={tool}"),
        None => format!("method={method}"),
    }
}

fn choice(option: &QuestionOption) -> Choice {
    let id = if option.key.is_empty() { &option.label } else { &option.key };
    Choice { id: id.clone(), label: option.label.clone(), description: option.description.clone() }
}

fn choices(request: &ServerRequest) -> Vec<Choice> {
    if !request.option_details.is_empty() {
        return request
            .option_details
            .iter()
            .map(|option| Choice { id: option.id.clone(), label: option.name.clone(), description: option.kind.clone() })
            .collect();
    }
    request.options.iter().map(|option| Choice { id: option.clone(), label: option.clone(), description: String::new() }).collect()
}

fn question(question: &QuestionItem) -> Question {
    Question {
        id: question.id.clone(),
        question: question.question.clone(),
        header: question.header.clone(),
        options: question.options.iter().map(choice).collect(),
        multi_select: question.multi_select,
        secret: question.secret,
    }
}

fn spec(asking: &Asking) -> Option<Spec> {
    let request = &asking.request;
    let operation_id = vendor_operation_key(&asking.session_id, &asking.turn_id, &request.request_id).ok()?;
    let confirm = request.kind == ServerRequestKind::Confirm;
    // A question nobody was given the text of cannot be answered: any answer would allow.
    if !confirm && request.questions.is_empty() {
        return None;
    }
    let mut binding = Binding {
        session_id: asking.session_id.clone(),
        workspace_id: asking.workspace_id.clone(),
        turn_id: asking.turn_id.clone(),
        vendor_request_id: request.request_id.clone(),
        worker_id: request.worker_id.clone(),
        ..Binding::default()
    };
    // Claude's summary is the tool's own name: the card titles itself with it.
    if confirm && request.method == CAN_USE_TOOL {
        binding.tool_name.clone_from(&request.summary);
    }
    let summary = if request.summary.is_empty() { request.method.clone() } else { request.summary.clone() };
    Some(Spec {
        operation_id,
        kind: if confirm { Kind::Confirm } else { Kind::Question },
        summary,
        detail: if confirm { request.detail.reveal().to_owned() } else { String::new() },
        risk: String::new(),
        grant_scope_label: String::new(),
        relayed: true,
        offers: Vec::new(),
        options: if confirm { choices(request) } else { Vec::new() },
        questions: if confirm { Vec::new() } else { request.questions.iter().map(question).collect() },
        body: String::new(),
        expires_at: None,
        binding,
    })
}

/// Each question's selected options, then what was typed: the secret value, else the text.
fn answers(ticket: &Ticket) -> Option<BTreeMap<String, Vec<String>>> {
    let mut out = BTreeMap::new();
    for answer in &ticket.resolution.as_ref()?.answers {
        let mut values = answer.option_ids.clone();
        match &answer.secret_value {
            // A value that is not text cannot reach the vendor as it is.
            Some(secret) if !secret.reveal().is_empty() => values.push(String::from_utf8(secret.reveal().clone()).ok()?),
            _ if !answer.text.is_empty() => values.push(answer.text.clone()),
            _ => {}
        }
        if !values.is_empty() {
            out.insert(answer.question_id.clone(), values);
        }
    }
    Some(out)
}

/// Only an answer and a denial have a form of Claude's; anything else is no decision.
fn translate(ticket: &Ticket, kind: ServerRequestKind) -> Option<Reply> {
    let end = ticket.resolution.as_ref()?;
    let question = kind == ServerRequestKind::Question;
    let reply = |decision, label: &str, note: &str| Some(Reply { decision, label: label.to_owned(), note: note.to_owned() });
    match end.outcome {
        Outcome::Answered if question => {
            let decision = Decision { allow: true, answers: answers(ticket)?, ..Decision::default() };
            reply(decision, Outcome::Answered.as_str(), "")
        }
        Outcome::Answered if !end.selected_option.is_empty() => {
            let session = end.selected_option == ALLOW_SESSION;
            let allow = session || end.selected_option == ALLOW;
            let decision = Decision { allow, allow_session: session, message: end.text.clone(), ..Decision::default() };
            reply(decision, &end.selected_option, &end.text)
        }
        Outcome::Denied if question => reply(Decision::default(), Outcome::Denied.as_str(), &end.text),
        Outcome::Denied => reply(Decision { message: end.text.clone(), ..Decision::default() }, DENY, &end.text),
        _ => None,
    }
}

impl Approvals {
    fn line(&self, what: &str, session_id: &str, vendor_id: &str, method: &str, tool: Option<&str>) {
        let asked = asked_words(method, tool);
        self.logger.log(LogLevel::Info, &format!("{what} session_id={session_id} request_id={vendor_id} {asked}"));
    }

    fn open_elsewhere(&self, session_id: &str, turn_id: &str, vendor_id: &str) -> bool {
        self.owner.pending().iter().any(|ticket| {
            let binding = &ticket.request.binding;
            ticket.request.relayed
                && binding.session_id == session_id
                && binding.vendor_request_id == vendor_id
                && binding.turn_id != turn_id
        })
    }

    /// Opens the request and waits for it beside the session. It returns at once.
    fn ask(self: &Arc<Self>, asking: Asking) {
        let admitted = !asking.turn_id.is_empty() && self.unlocked() && asking.gate.open(&asking.turn_id);
        let spec = admitted.then(|| spec(&asking)).flatten();
        let Asking { session_id, turn_id, request, session, gate, .. } = asking;
        let Some(spec) = spec else { return refuse(session, request.request_id) };
        // One vendor id open in two turns would let the card of one answer the other. Both end:
        // whoever waits for the open one tells the vendor.
        if self.open_elsewhere(&session_id, &turn_id, &request.request_id) {
            self.owner.cancel_vendor_request(&session_id, &request.request_id);
            let tool = logged_tool(&request);
            self.line("a reused vendor request was refused", &session_id, &request.request_id, &request.method, tool.as_deref());
            return;
        }
        let operation_id = spec.operation_id.clone();
        let secret = spec.questions.iter().filter(|question| question.secret).map(|question| question.id.clone()).collect();
        let (ticket, opened) = match self.owner.ensure(spec) {
            Ok(ensured) => ensured,
            Err(err) => {
                self.logger.log(LogLevel::Warn, &format!("a vendor request was refused: {} session_id={session_id}", err.code()));
                return refuse(session, request.request_id);
            }
        };
        // Asked twice before it was delivered: the first one answers it.
        if !opened {
            return;
        }
        // Before the request is read again: an end in between is seen by one of the two.
        let ended = self.waiters.register(&ticket.request_id);
        let tool = logged_tool(&request);
        let asked = Asked {
            session_id,
            turn_id,
            request_id: ticket.request_id,
            operation_id,
            vendor_id: request.request_id,
            method: request.method,
            tool,
            kind: request.kind,
            secret,
            session,
            gate,
        };
        self.line("approval relayed", &asked.session_id, &asked.vendor_id, &asked.method, asked.tool.as_deref());
        tokio::spawn(Arc::clone(self).deliver(asked, ended));
    }

    async fn deliver(self: Arc<Self>, asked: Asked, ended: oneshot::Receiver<()>) {
        if self.owner.lookup(&asked.request_id).is_some_and(|ticket| ticket.resolution.is_none()) {
            // The sender is dropped when the request ends, however it ends.
            let _ = ended.await;
        }
        self.waiters.end(&asked.request_id);
        // A lock that came between, even one undone since, holds the answer back.
        let vault = self.vault.snapshot().revision;
        // A grant for the session may change the permission mode, so the line of those changes
        // is taken as soon as the answer is in, before the record waits for the actor: a mode
        // the user asks for after answering follows the grant. It holds back nothing that could
        // be sent meanwhile, since a change needs the same actor and the same input of the CLI,
        // and one that waits too long gives up with nothing sent.
        let granting = self
            .owner
            .lookup(&asked.request_id)
            .and_then(|ticket| ticket.resolution)
            .is_some_and(|end| end.selected_option == ALLOW_SESSION);
        let line = if granting { Some(asked.gate.mode_line().await) } else { None };
        let decision = self.decide(&asked).await;
        let users = decision.is_some();
        // Asked by the session when the write is next: a stop, a lock or the end of the turn that
        // came meanwhile holds the answer back. The session forgets a stop when its turn ends,
        // which the owner does not.
        let (approvals, gate) = (Arc::clone(&self), Arc::clone(&asked.gate));
        let (session_id, turn_id) = (asked.session_id.clone(), asked.turn_id.clone());
        let admit = Box::new(move || {
            approvals.vault.snapshot().revision == vault && gate.open(&turn_id) && !approvals.owner.turn_cancelled(&session_id, &turn_id)
        });
        // Nothing to admit: the refusal is written whatever happened.
        let admit: Admit = if users { admit } else { Box::new(|| true) };
        let written = asked.session.resolve(&asked.vendor_id, decision.unwrap_or_else(failed), admit).await;
        match written {
            Ok(()) if line.is_some() => asked.gate.record_mode().await,
            // A refusal that fails found the request answered already, or no session; a session
            // that ended closes itself and says why.
            Err(err) if users && err.to_string() != session_closed().to_string() => {
                self.logger.log(
                    LogLevel::Warn,
                    &format!(
                        "an approval decision was not written, closing the session session_id={} code={}",
                        asked.session_id,
                        err.code()
                    ),
                );
                asked.gate.undelivered();
            }
            _ => {}
        }
    }

    /// The user's decision, taken once and recorded; `None` when there is none to deliver.
    async fn decide(&self, asked: &Asked) -> Option<Decision> {
        if !asked.gate.open(&asked.turn_id) {
            return None;
        }
        let ticket = self.owner.take_relayed(&asked.request_id).ok()?;
        let Reply { decision, label, note } = translate(&ticket, asked.kind)?;
        let answered_by = ticket.resolution.as_ref().map_or("", |end| end.answered_by.as_str());
        self.logger.log(
            LogLevel::Info,
            &format!(
                "approval answered session_id={} request_id={} {} decision={label} answered_by={answered_by}",
                asked.session_id,
                asked.vendor_id,
                asked_words(&asked.method, asked.tool.as_deref())
            ),
        );
        let grant = ticket.request.options.iter().find(|option| option.id == ALLOW_SESSION).filter(|_| decision.allow_session);
        let body = Body {
            operation_id: &asked.operation_id,
            method: &asked.method,
            request_id: &asked.vendor_id,
            decision: &label,
            note: &note,
            grant: grant.map_or("", |option| option.description.as_str()),
            answers: decision.answers.iter().filter(|(id, _)| !asked.secret.contains(id)).map(|(id, v)| (id.as_str(), v)).collect(),
        };
        let payload = Secret::new(go_json(&body));
        let decided = Decided { method: asked.method.clone(), decision: label.clone(), payload };
        asked.gate.record(asked.turn_id.clone(), decided).await.then_some(decision)
    }
}

pub(super) struct Relay(pub(super) Arc<Approvals>);

impl RequestRelay for Relay {
    fn relay(&self, asking: Asking) {
        self.0.ask(asking);
    }

    fn cancel_request(&self, session_id: &str, request_id: &str) {
        self.0.owner.cancel_vendor_request(session_id, request_id);
    }

    fn cancel_turn(&self, session_id: &str, turn_id: &str) {
        self.0.owner.cancel_turn(session_id, turn_id);
    }

    fn withdraw_turn(&self, session_id: &str, turn_id: &str) {
        self.0.owner.withdraw_turn(session_id, turn_id);
    }

    fn end_session(&self, session_id: &str) {
        self.0.owner.reset_session(session_id);
    }

    fn shutdown(&self) {
        self.0.shutdown();
    }
}
