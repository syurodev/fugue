//! The live controls of the fake session: each request is recorded and may be held or refused.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use fugue_vendor_contract::{
    turn_not_running, Admit, ContextUsage, Controls, Decision, InterruptReceipt, McpAuth, McpServerStatus, SendNow, TurnRef,
};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::fake::FakeSession;

/// Whether the sessions offer to take a waiting message at once, and what they answer: `delivering` unless said.
#[derive(Default)]
pub(super) struct Hurrying {
    pub(super) offered: AtomicBool,
    pub(super) answer: Mutex<Option<SendNow>>,
}

impl FakeSession {
    /// Writes the answer of a relayed request, asking first whether it may still go.
    pub(super) fn answer<'a>(&'a self, request_id: &'a str, decision: Decision, admit: Admit) -> BoxFuture<'a, Result<(), Error>> {
        async move {
            self.vendor.answer_gate.pass().await;
            let decision = if admit() { decision } else { Decision { failed: true, ..Decision::default() } };
            let fails = *self.vendor.resolve_fails.lock().unwrap();
            if let Some(fails) = fails.filter(|_| !decision.failed) {
                self.vendor.resolved.notify_one();
                return Err(fails());
            }
            self.vendor.decisions.lock().unwrap().push((request_id.to_owned(), decision.allow, decision.failed));
            self.vendor.answers.lock().unwrap().push(decision);
            self.vendor.resolved.notify_one();
            Ok(())
        }
        .boxed()
    }
}

impl Controls for FakeSession {
    fn set_permission_mode<'a>(&'a self, mode: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        async move {
            self.vendor.control(format!("mode {mode}")).await?;
            mode.clone_into(&mut self.vendor.mode.lock().unwrap());
            Ok(())
        }
        .boxed()
    }

    fn set_model<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        self.vendor.control(format!("model {model}")).boxed()
    }

    fn set_effort<'a>(&'a self, effort: &'a str) -> BoxFuture<'a, Result<String, Error>> {
        async move { self.vendor.control(format!("effort {effort}")).await.map(|()| effort.to_owned()) }.boxed()
    }

    fn context_usage(&self) -> BoxFuture<'_, Result<ContextUsage, Error>> {
        async {
            self.vendor.control("usage".to_owned()).await?;
            Ok(ContextUsage { used_tokens: 5, ..ContextUsage::default() })
        }
        .boxed()
    }

    fn mcp_status(&self) -> BoxFuture<'_, Result<Vec<McpServerStatus>, Error>> {
        async { self.vendor.control("mcp status".to_owned()).await.map(|()| Vec::new()) }.boxed()
    }

    fn mcp_reconnect<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        self.vendor.control(format!("reconnect {name}")).boxed()
    }

    fn mcp_toggle<'a>(&'a self, name: &'a str, enabled: bool) -> BoxFuture<'a, Result<(), Error>> {
        self.vendor.control(format!("toggle {name} {enabled}")).boxed()
    }

    fn mcp_authenticate<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<McpAuth, Error>> {
        async move {
            self.vendor.control(format!("authenticate {name}")).await?;
            Ok(McpAuth { auth_url: Secret::new("https://login.example/oauth".to_owned()), callback_expected: true })
        }
        .boxed()
    }

    fn mcp_submit_callback_url<'a>(&'a self, name: &'a str, _callback_url: &'a Secret<String>) -> BoxFuture<'a, Result<(), Error>> {
        self.vendor.control(format!("callback {name}")).boxed()
    }

    fn stop_task<'a>(&'a self, task_id: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        self.vendor.control(format!("stop task {task_id}")).boxed()
    }

    fn background_task<'a>(&'a self, tool_use_id: &'a str) -> BoxFuture<'a, Result<bool, Error>> {
        async move { self.vendor.control(format!("background {tool_use_id}")).await.map(|()| true) }.boxed()
    }

    fn cancel_queued<'a>(&'a self, turn: &'a TurnRef) -> BoxFuture<'a, Result<InterruptReceipt, Error>> {
        async move {
            if self.vendor.cancel_refused.load(Ordering::SeqCst) {
                return Err(turn_not_running());
            }
            self.vendor.control(format!("cancel queued {}", turn.id)).await?;
            Ok(InterruptReceipt { cancelled: vec!["m1".to_owned()], still_queued: Vec::new() })
        }
        .boxed()
    }

    fn offers_send_now(&self) -> bool {
        self.vendor.hurry.offered.load(Ordering::SeqCst)
    }

    fn send_now<'a>(&'a self, turn: &'a TurnRef, token: &'a str, admit: Admit) -> BoxFuture<'a, Result<SendNow, Error>> {
        async move {
            // The gate stands for the wait for the writer: what may still be written is asked after it.
            self.vendor.control(format!("send now {} {token}", turn.id)).await?;
            if !admit() {
                return Err(turn_not_running());
            }
            Ok(self.vendor.hurry.answer.lock().unwrap().unwrap_or(SendNow::Delivering))
        }
        .boxed()
    }
}
