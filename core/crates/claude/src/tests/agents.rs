//! Who asks: a request that names a subagent belongs to that run, for as long as it runs
//! (FUG-665).

use std::sync::Arc;

use fugue_transcript::Content;
use fugue_vendor_contract::{Asker, CloseReason, Decision, Observation, Session};
use serde_json::{json, Value};

use super::normalizer;
use super::security::{Mask, SECRET};
use super::session::{admitted, input, open, until, written, Dir};
use crate::Normalizer;

fn feed(n: &mut Normalizer, frame: &Value) -> Observation {
    n.normalize(frame.to_string().as_bytes()).unwrap()
}

/// The `Agent` call `id` of the lead.
fn call(n: &mut Normalizer, id: &str) -> Observation {
    let input = json!({"subagent_type":"general-purpose","description":"slow job","prompt":"wait, then list the files"});
    let content = json!([{"type":"tool_use","id":id,"name":"Agent","input":input}]);
    feed(n, &json!({"type":"assistant","message":{"id":format!("msg-{id}"),"content":content}}))
}

fn started(n: &mut Normalizer, id: &str, agent: &str, background: bool) -> Observation {
    let frame = json!({"type":"system","subtype":"task_started","tool_use_id":id,"task_id":agent,"description":"slow job",
        "is_backgrounded":background});
    feed(n, &frame)
}

fn result_of(n: &mut Normalizer, id: &str, agent: &str, receipt: bool) -> Observation {
    let content = json!([{"type":"tool_result","tool_use_id":id,"content":"done"}]);
    let mut frame = json!({"type":"user","message":{"content":content}});
    if receipt {
        frame["tool_use_result"] = json!({"isAsync":true,"status":"async_launched","agentId":agent});
    }
    feed(n, &frame)
}

fn lead_ends(n: &mut Normalizer) -> Observation {
    feed(n, &json!({"type":"result","subtype":"success"}))
}

fn notified(n: &mut Normalizer, id: &str, agent: &str) -> Observation {
    feed(n, &json!({"type":"system","subtype":"task_notification","tool_use_id":id,"task_id":agent,"status":"completed"}))
}

/// Who the request `id` comes from, when it names `agent`.
fn asker(n: &mut Normalizer, id: &str, agent: &str) -> Asker {
    let mut request = json!({"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"tool_use_id":id});
    if !agent.is_empty() {
        request["agent_id"] = json!(agent);
    }
    let observation = feed(n, &json!({"type":"control_request","request_id":id,"request":request}));
    observation.server_request.unwrap().asker
}

fn known(asker: Asker) -> (String, String, String) {
    let Asker::Subagent(run) = asker else { panic!("not a subagent that is known") };
    (run.agent_id, run.turn_id, run.description)
}

fn run(agent: &str) -> (String, String, String) {
    (agent.to_owned(), "turn-1".to_owned(), "slow job".to_owned())
}

/// A background run, launched and answered with its receipt, and the lead's turn over.
fn launched() -> Normalizer {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    call(&mut n, "toolu_a");
    assert!(started(&mut n, "toolu_a", "agent-1", true).ended_agents.is_empty());
    assert!(result_of(&mut n, "toolu_a", "agent-1", true).ended_agents.is_empty());
    assert!(lead_ends(&mut n).ended_agents.is_empty());
    n
}

#[test]
fn a_background_subagent_is_known_after_the_leads_turn_and_until_it_ends() {
    let mut n = launched();
    assert_eq!(known(asker(&mut n, "r1", "agent-1")), run("agent-1"));
    assert!(asker(&mut n, "r2", "") == Asker::Lead);
    // A run nobody announced, as a forked skill is, and one that ended.
    assert!(asker(&mut n, "r3", "agent-2") == Asker::UnknownSubagent);
    assert_eq!(notified(&mut n, "toolu_a", "agent-1").ended_agents, ["agent-1"]);
    assert!(asker(&mut n, "r4", "agent-1") == Asker::EndedSubagent);
    // The end of a run the host was never told of is an end too.
    assert!(notified(&mut n, "toolu_x", "agent-2").ended_agents.is_empty());
    assert!(asker(&mut n, "r5", "agent-2") == Asker::EndedSubagent);
}

#[test]
fn a_run_in_the_turn_ends_with_its_result_and_every_run_with_the_stream() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    call(&mut n, "toolu_f");
    started(&mut n, "toolu_f", "agent-f", false);
    assert_eq!(known(asker(&mut n, "r1", "agent-f")), run("agent-f"));
    assert_eq!(result_of(&mut n, "toolu_f", "agent-f", false).ended_agents, ["agent-f"]);
    assert!(asker(&mut n, "r2", "agent-f") == Asker::EndedSubagent);

    let mut n = launched();
    assert_eq!(n.finish().ended_agents, ["agent-1"]);
}

#[test]
fn a_nested_run_asks_under_its_own_name_while_its_owner_runs() {
    let mut n = launched();
    let input = json!({"subagent_type":"general-purpose","description":"slow job","prompt":"look deeper"});
    let content = json!([{"type":"tool_use","id":"toolu_n","name":"Agent","input":input}]);
    feed(&mut n, &json!({"type":"assistant","parent_tool_use_id":"toolu_a","message":{"id":"msg-n","content":content}}));
    started(&mut n, "toolu_n", "agent-n", true);
    assert_eq!(known(asker(&mut n, "r1", "agent-n")), run("agent-n"));
    assert_eq!(notified(&mut n, "toolu_n", "agent-n").ended_agents, ["agent-n"]);
    assert!(asker(&mut n, "r2", "agent-n") == Asker::EndedSubagent);
    assert_eq!(known(asker(&mut n, "r3", "agent-1")), run("agent-1"));
    // One that is still running goes with its owner.
    started(&mut n, "toolu_n", "agent-n", true);
    let mut ended = notified(&mut n, "toolu_a", "agent-1").ended_agents;
    ended.sort_unstable();
    assert_eq!(ended, ["agent-1", "agent-n"]);
}

#[test]
fn a_resumed_run_may_ask_again() {
    let mut n = launched();
    notified(&mut n, "toolu_a", "agent-1");
    assert!(asker(&mut n, "r0", "agent-1") == Asker::EndedSubagent);
    n.begin_turn("turn-2");
    let content = json!([{"type":"tool_use","id":"toolu_s","name":"SendMessage","input":{"to":"agent-1"}}]);
    feed(&mut n, &json!({"type":"assistant","message":{"id":"msg-s","content":content}}));
    started(&mut n, "toolu_s", "agent-1", true);
    // Recorded in the turn that started it, where its item is.
    assert_eq!(known(asker(&mut n, "r1", "agent-1")), run("agent-1"));
}

#[test]
fn the_subagent_item_keeps_what_it_was_told_to_do() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    let records = call(&mut n, "toolu_a").records;
    let Some(Content::Subagent(content)) = &records[0].content else { panic!("no subagent item") };
    assert_eq!((content.description.as_str(), content.prompt.as_str()), ("slow job", "wait, then list the files"));
}

/// The `Agent` call `toolu_a` told `prompt`, and its run announced as `described`.
fn told(n: &mut Normalizer, prompt: &str, described: &str) -> Observation {
    let input = json!({"description":format!("slow {SECRET} {}", "d".repeat(400)),"prompt":prompt});
    let content = json!([{"type":"tool_use","id":"toolu_a","name":"Agent","input":input}]);
    let called = feed(n, &json!({"type":"assistant","message":{"id":"msg-a","content":content}}));
    feed(
        n,
        &json!({"type":"system","subtype":"task_started","tool_use_id":"toolu_a","task_id":"agent-1",
        "description":described,"is_backgrounded":true}),
    );
    called
}

#[test]
fn what_is_kept_of_a_subagent_is_cut_and_its_name_masked() {
    let named = |described: &str| {
        let mut n = Normalizer::new("session-1", Arc::new(Mask));
        n.begin_turn("turn-1");
        let records = told(&mut n, &"p".repeat(10_000), described).records;
        let Some(Content::Subagent(content)) = &records[0].content else { panic!("no subagent item") };
        // As much as the row of the prompt shows.
        assert_eq!(content.prompt.len(), 4096);
        let (_, _, name) = known(asker(&mut n, "r1", "agent-1"));
        assert!(name.len() <= 160 && !name.contains(SECRET) && name.contains("***"), "{name}");
        name
    };
    // Short enough to be taken as it is, and longer than is kept.
    named(&format!("job {SECRET}"));
    assert_eq!(named(&format!("job {SECRET} {}", "x".repeat(400))).len(), 160);
    // Announced without a name: the call's description stands in for it.
    assert!(named("").starts_with("slow ***"));
}

#[test]
fn the_runs_that_may_ask_are_bounded() {
    let mut n = launched();
    // `agent-1` is one of them.
    for at in 1..4096 {
        started(&mut n, "toolu_a", &format!("run-{at}"), true);
    }
    assert_eq!(known(asker(&mut n, "r1", "run-4095")), run("run-4095"));
    started(&mut n, "toolu_a", "one-too-many", true);
    assert!(asker(&mut n, "r2", "one-too-many") == Asker::UnknownSubagent);
}

#[tokio::test]
async fn a_subagent_of_the_cli_is_answered_after_the_leads_turn() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "subagent").await;
    let turn = session.send(input("go")).await.unwrap();
    let seen = until(&mut events, |o| o.server_request.is_some()).await;
    assert!(seen.iter().any(|o| o.turn_end.is_some()), "asked before the turn ended");
    let request = seen.into_iter().rev().find_map(|o| o.server_request).unwrap();
    assert_eq!(known(request.asker), ("agent-1".to_owned(), turn.id, "slow job".to_owned()));
    let decision = Decision { allow: true, ..Decision::default() };
    session.resolve(&request.request_id, decision, admitted()).await.unwrap();
    until(&mut events, |o| o.ended_agents == ["agent-1"]).await;
    assert_eq!(written(&dir, r#""behavior":"allow""#), 1);
    session.close(CloseReason::UserRequest).await.unwrap();
}
