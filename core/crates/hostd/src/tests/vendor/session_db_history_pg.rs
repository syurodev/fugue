//! Minimal fake PostgreSQL server for `session_db_history` tests (handles startup, role check,
//! and simple/extended query framing with a toggleable powerful-role flag).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

async fn pg_frame(s: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    s.write_u8(tag).await?;
    s.write_all(&i32::try_from(body.len() + 4).unwrap().to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

pub(super) async fn start_role_pg_stall(
    powerful: Arc<AtomicBool>,
    stall_role: Arc<AtomicBool>,
    role_started: Arc<Notify>,
) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let (powerful, stall_role, role_started) = (Arc::clone(&powerful), Arc::clone(&stall_role), Arc::clone(&role_started));
            tokio::spawn(async move {
                let mut hdr = [0u8; 8];
                if s.read_exact(&mut hdr).await.is_err() {
                    return;
                }
                let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                if code == 80877102 {
                    let mut rest = [0u8; 8];
                    let _ = s.read_exact(&mut rest).await;
                    return;
                }
                let mut rest = vec![0u8; len.saturating_sub(8)];
                let _ = s.read_exact(&mut rest).await;
                let _ = pg_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                let _ = pg_frame(&mut s, b'S', b"client_encoding\0UTF8\0").await;
                let _ = pg_frame(&mut s, b'S', b"standard_conforming_strings\0on\0").await;
                let _ = pg_frame(&mut s, b'K', &[0, 0, 0, 1, 0, 0, 0, 2]).await;
                let _ = pg_frame(&mut s, b'Z', b"I").await;
                let mut cur_sql = String::new();
                let mut tx = b'I';
                while let Ok(tag) = s.read_u8().await {
                    let Ok(mlen) = s.read_i32().await else { break };
                    let mut body = vec![0u8; (mlen as usize).saturating_sub(4)];
                    if !body.is_empty() && s.read_exact(&mut body).await.is_err() {
                        break;
                    }
                    match tag {
                        b'X' => break,
                        b'Q' => {
                            let q = String::from_utf8_lossy(body.split(|&b| b == 0).next().unwrap_or(&[]));
                            tx = if q.starts_with("BEGIN") { b'T' } else { b'I' };
                            let _ = pg_frame(&mut s, b'C', b"OK\0").await;
                            let _ = pg_frame(&mut s, b'Z', &[tx]).await;
                        }
                        b'P' => {
                            let i = body.iter().position(|&b| b == 0).unwrap_or(0);
                            let after = &body[i + 1..];
                            let e = after.iter().position(|&b| b == 0).unwrap_or(after.len());
                            cur_sql = String::from_utf8_lossy(&after[..e]).into_owned();
                            let _ = pg_frame(&mut s, b'1', &[]).await;
                        }
                        b'B' => {
                            let _ = pg_frame(&mut s, b'2', &[]).await;
                        }
                        b'D' => {
                            let mut t = Vec::new();
                            t.extend_from_slice(&1i16.to_be_bytes());
                            t.extend_from_slice(b"bool\0");
                            t.extend_from_slice(&0u32.to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            t.extend_from_slice(&16u32.to_be_bytes());
                            t.extend_from_slice(&(-1i16).to_be_bytes());
                            t.extend_from_slice(&(-1i32).to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            let _ = pg_frame(&mut s, b'T', &t).await;
                        }
                        b'C' => {
                            let _ = pg_frame(&mut s, b'3', &[]).await;
                        }
                        b'E' => {
                            if cur_sql.contains("pg_has_role") {
                                if stall_role.load(Ordering::SeqCst) {
                                    role_started.notify_waiters();
                                    std::future::pending::<()>().await;
                                }
                                let mut d = Vec::new();
                                d.extend_from_slice(&1i16.to_be_bytes());
                                d.extend_from_slice(&1i32.to_be_bytes());
                                d.push(if powerful.load(Ordering::SeqCst) { b't' } else { b'f' });
                                let _ = pg_frame(&mut s, b'D', &d).await;
                            }
                            let _ = pg_frame(&mut s, b'C', b"SELECT 1\0").await;
                        }
                        b'S' => {
                            let _ = pg_frame(&mut s, b'Z', &[tx]).await;
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (port, task)
}

#[tokio::test(flavor = "multi_thread")]
async fn session_end_during_resumed_history_read_refuses_without_data() {
    use super::super::session_tools::PID;
    use super::HistRig;
    use fugue_interaction::Outcome as IxOutcome;
    use std::time::Duration;

    let rig = HistRig::start_with_patterns("full", false, "dev", vec![]).await;
    let ctx = rig.served.connection(1, Some(PID));
    let call = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let ticket = rig.wait_card().await;
    // Stall the post-approval role check so we can revoke the session mid-resumed-read.
    // Register the Notified waiter BEFORE answering the card so no signal is missed (Item 6).
    rig.stall_role.store(true, Ordering::SeqCst);
    {
        let role_wait = rig.role_started.notified();
        tokio::pin!(role_wait);
        role_wait.as_mut().enable();
        rig.answer(&ticket, IxOutcome::AllowedOnce).await;
        assert!(tokio::time::timeout(Duration::from_secs(5), role_wait).await.is_ok(), "post-card role check did not start");
    }
    rig.host.service.tokens().revoke_all();
    let out = tokio::time::timeout(Duration::from_secs(5), call).await.unwrap().unwrap().unwrap();
    assert!(out.is_error && !out.text.contains("own-val") && !out.text.contains("other-secret"), "{}", out.text);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn later_drop_guard_history_closed_recheck_and_resume_live_check() {
    use super::super::session_tools::PID;
    use super::HistRig;
    use crate::services::sessiontools::RUNNING;
    use fugue_interaction::Outcome as IxOutcome;
    use futures::FutureExt;
    use std::time::Duration;

    // Item 8.1: LaterDropGuard drops the ticket when aborted while waiting for slot_after_card().
    let rig = HistRig::start_with_patterns("full", false, "dev", vec![]).await;
    let ctx = rig.served.connection(1, Some(PID));
    let binding = rig.host.service.tokens().verify(&rig.token).unwrap();
    let limits = rig.host.service.tokens().limits(&binding).unwrap();

    let call = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let ticket = rig.wait_card().await;
    let mut held = Vec::with_capacity(RUNNING);
    for _ in 0..RUNNING {
        held.push(limits.slot().await.unwrap());
    }
    rig.answer(&ticket, IxOutcome::AllowedOnce).await;
    // Wait deterministically until `later.ready` resolved the ticket to Approved while all run
    // slots stay occupied (so `call_group` is parked in `slot_after_card().await`).
    assert!(
        tokio::time::timeout(
            Duration::from_secs(5),
            super::super::session_heavy::until("ticket approved", || rig.db_agent.tickets().approved_count() == 1),
        )
        .await
        .is_ok(),
        "ticket was not approved"
    );
    call.abort();
    let _ = call.await;
    drop(held);
    assert_eq!(rig.db_agent.tickets().ticket_count(), 0, "LaterDropGuard must drop the approved ticket on abort");

    // Item 8.2 & 5: history_closed() recheck after prepare_history_card drops ticket, returns closed
    // error, and charges the rate limit only ONCE (29 more calls succeed before rate limit).
    let rig2 = HistRig::start_with_patterns("full", false, "dev", vec![]).await;
    let ctx2 = rig2.served.connection(1, Some(PID));
    rig2.db_tools.set_after_prepare_card_hook(Box::new(|lims| {
        lims.history_denied();
        lims.history_denied();
        lims.history_denied();
    }));
    let closed =
        tokio::time::timeout(Duration::from_secs(5), rig2.served.tools.call_tool(ctx2, rig2.call_req("all"))).await.unwrap().unwrap();
    assert!(closed.is_error && closed.text.contains("last full history reads"), "{}", closed.text);
    assert!(rig2.served.approvals.pending().is_empty());
    // 29 more `own` calls must succeed (total 30 including the refused `all` call).
    for i in 0..29 {
        let r =
            tokio::time::timeout(Duration::from_secs(5), rig2.served.tools.call_tool(ctx2, rig2.call_req("own"))).await.unwrap().unwrap();
        assert!(!r.is_error, "call {i} should pass rate limit: {}", r.text);
    }
    let limited =
        tokio::time::timeout(Duration::from_secs(5), rig2.served.tools.call_tool(ctx2, rig2.call_req("own"))).await.unwrap().unwrap();
    assert!(limited.is_error && limited.text.contains("30 database calls"), "{}", limited.text);
    rig2.stop().await;

    // Item 8.3: tokens.live(caller) check after a resumed history read blocks returning entries.
    let call_l = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let t_l = rig.wait_card().await;
    let tokens_h = Arc::clone(rig.host.service.tokens());
    rig.db_agent
        .set_after_history_read_hook(Box::new(move || {
            async move {
                tokens_h.revoke_all();
            }
            .boxed()
        }))
        .await;
    rig.answer(&t_l, IxOutcome::AllowedOnce).await;
    let out_l = tokio::time::timeout(Duration::from_secs(5), call_l).await.unwrap().unwrap().unwrap();
    assert!(
        out_l.is_error && out_l.text.contains("session ended") && !out_l.text.contains("own-val") && !out_l.text.contains("other-secret"),
        "{}",
        out_l.text
    );
    rig.stop().await;
}
