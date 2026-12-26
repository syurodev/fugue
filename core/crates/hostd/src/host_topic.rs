//! The topics the host itself owns: `host` (client counts and draining) and `interaction`. The
//! payloads are those of `internal/app/hosttopic.go`.
//!
//! Callers: `state`, and `main` at start.

use std::sync::{Arc, Weak};

use fugue_platform::errcode::{Code, Error};

use crate::events::{Event, EventHub, DEFAULT_RING_CAP};
use crate::state::{ClientCounts, HostState};

const HOST: &str = "host";
/// No Rust service raises an interaction yet, so the pending ones are always none.
const INTERACTION: &str = "interaction";

pub(crate) fn register(hub: &EventHub, state: &Arc<HostState>) -> Result<(), Error> {
    let state: Weak<HostState> = Arc::downgrade(state);
    hub.register_ephemeral(HOST, DEFAULT_RING_CAP, move || {
        let state = state.upgrade().ok_or_else(|| Error::new(Code::Internal, "the host state is gone"))?;
        Ok(host_state(state.client_counts(), state.is_draining()))
    })?;
    hub.register_ephemeral(INTERACTION, DEFAULT_RING_CAP, || Ok(b"[]".to_vec()))
}

fn host_state(counts: ClientCounts, draining: bool) -> Vec<u8> {
    let clients = serde_json::json!({
        "TUI": counts.tui,
        "CLI": counts.cli,
        "App": counts.app,
        "AppBackground": counts.app_background,
        "Total": counts.total,
    });
    serde_json::json!({ "clients": clients, "draining": draining }).to_string().into_bytes()
}

pub(crate) fn publish_clients(hub: &EventHub, counts: ClientCounts, draining: bool) {
    publish(hub, Event::new("host.clients", host_state(counts, draining)));
}

pub(crate) fn publish_draining(hub: &EventHub, reason: &str) {
    publish(hub, Event::new("host.draining", serde_json::json!({ "reason": reason }).to_string().into_bytes()));
}

/// Only a test runs without the topic registered.
fn publish(hub: &EventHub, event: Event) {
    let _unregistered = hub.publish(HOST, event);
}
