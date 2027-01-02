//! End-to-end audit and rate-limit tests for abandoned `fugue_db_history` approval cards:
//! - Dropped waiting card writes exactly one audit line and charges the rate limit only once.
//! - Session ended while card waits writes exactly one audit line and charges the rate limit once.
//! - Early returns in `DbTools::resume` (revoked token or dropped `SessionTokens`) write exactly
//!   one audit line and do not charge the rate limit.
//! - Concurrent `history_closed()` recheck in `start_history_card` writes exactly one audit line
//!   and charges the rate limit only once.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use tokio_util::sync::CancellationToken;

use super::super::session_tools::PID;
use super::HistRig;
use crate::services::database::agent::{HistoryArgs, TicketState, DB_HISTORY_TOOL};
use crate::services::sessiontools::{DbTools, ToolGroup};

fn history_audit_lines(rig: &HistRig) -> Vec<String> {
    rig.host
        .log()
        .lines()
        .filter(|l| l.contains("audit=database_agent") && l.contains("tool=fugue_db_history"))
        .map(str::to_owned)
        .collect()
}

fn history_args(conn_id: &str) -> HistoryArgs {
    HistoryArgs { connection_id: conn_id.to_owned(), search: String::new(), limit: 10, scope_all: true }
}

async fn count_remaining_budget(rig: &HistRig, ctx: fugue_rpc::CallContext) -> usize {
    let mut allowed = 0usize;
    for _ in 0..35 {
        let req = fugue_proto::generated::fugue::sessiontools::v1::CallToolRequest {
            name: "fugue_db_connections".to_owned(),
            arguments: b"{}".to_vec(),
            ..Default::default()
        };
        let out = rig.served.tools.call_tool(ctx, req).await.unwrap();
        if out.text.contains("database.agent_rate_limited") {
            break;
        }
        allowed += 1;
    }
    allowed
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_history_card_audits_once_and_charges_rate_limit_once() {
    let rig = HistRig::start("full", false).await;
    let ctx = rig.served.connection(1, Some(PID));
    let call_drop = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let _td = rig.wait_card().await;
    call_drop.abort();
    let _ = call_drop.await;

    let lines = history_audit_lines(&rig);
    assert_eq!(lines.len(), 1, "expected 1 audit line, got: {lines:?}");
    assert!(lines[0].contains("result=database.agent_refused"), "{}", lines[0]);
    assert_eq!(count_remaining_budget(&rig, ctx).await, 29, "dropped card must charge rate limit only once");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn session_end_while_history_card_waits_audits_once_and_charges_once() {
    let rig = HistRig::start("full", false).await;
    let ctx = rig.served.connection(1, Some(PID));
    let binding = rig.host.service.tokens().verify(&rig.token).unwrap();
    let call = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let _t = rig.wait_card().await;
    rig.host.service.tokens().revoke_all();
    let err = call.await.unwrap();
    assert!(err.is_err(), "session end must fail the waiting call");

    let lines = history_audit_lines(&rig);
    assert_eq!(lines.len(), 1, "expected 1 audit line, got: {lines:?}");
    assert!(lines[0].contains("result=database.agent_refused"), "{}", lines[0]);

    // Also verify early return in DbTools::resume when token is revoked audits once without charging.
    let tid = rig.db_agent.tickets().create_pending("run-rev", &binding.session_id, history_args(&rig.conn.id), &rig.conn).unwrap();
    rig.db_agent.tickets().resolve(&tid, TicketState::Approved);
    let out = rig.db_tools.resume(&binding, DB_HISTORY_TOOL, tid.into_bytes(), CancellationToken::new()).await;
    assert!(out.is_error);
    let lines = history_audit_lines(&rig);
    assert_eq!(lines.len(), 2, "expected 2 audit lines after revoked resume, got: {lines:?}");
    assert!(lines[1].contains("result=database.agent_refused"), "{}", lines[1]);

    // Also verify early return in DbTools::resume when Weak<SessionTokens> is dead audits once.
    let dead_tools = DbTools::new(
        Arc::clone(&rig.db_agent),
        Arc::clone(&rig.host.transcripts),
        Arc::clone(&rig.served.approvals),
        rig.host.data.vault.clone(),
        std::sync::Weak::new(),
    );
    let tid2 = rig.db_agent.tickets().create_pending("run-dead", &binding.session_id, history_args(&rig.conn.id), &rig.conn).unwrap();
    rig.db_agent.tickets().resolve(&tid2, TicketState::Approved);
    let out2 = dead_tools.resume(&binding, DB_HISTORY_TOOL, tid2.into_bytes(), CancellationToken::new()).await;
    assert!(out2.is_error);
    let lines = history_audit_lines(&rig);
    assert_eq!(lines.len(), 3, "expected 3 audit lines after dead-tokens resume, got: {lines:?}");
    assert!(lines[2].contains("result=database.agent_refused"), "{}", lines[2]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_history_closed_recheck_audits_once_and_charges_once() {
    let rig = HistRig::start("full", false).await;
    let ctx = rig.served.connection(1, Some(PID));
    rig.db_tools.set_after_prepare_card_hook(Box::new(|limits| {
        limits.history_denied();
        limits.history_denied();
        limits.history_denied();
    }));
    let out = rig.served.tools.call_tool(ctx, rig.call_req("all")).await.unwrap();
    assert!(out.is_error && out.text.contains("last full history reads"), "{}", out.text);

    let lines = history_audit_lines(&rig);
    assert_eq!(lines.len(), 1, "expected 1 audit line, got: {lines:?}");
    assert!(lines[0].contains(Code::DatabaseAgentRefused.as_str()), "{}", lines[0]);
    assert_eq!(count_remaining_budget(&rig, ctx).await, 29, "closed recheck must charge rate limit only once");
    rig.stop().await;
}
