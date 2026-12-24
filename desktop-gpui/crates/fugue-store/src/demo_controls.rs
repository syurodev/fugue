//! The demo's session controls (FUG-581): made-up context usage and MCP servers, one in each state, so the chips and
//! their panels can be seen and photographed. Antigravity has neither, as with the real host. Nothing leaves the app.

use fugue_hostlink::{
    ContextCategory, ContextUsage, ControlFailure, ControlsCommand, ControlsUpdate, McpAuth, McpServer, McpState, VendorKind,
};

#[derive(Debug)]
pub(crate) struct DemoControls {
    vendor: VendorKind,
    servers: Vec<McpServer>,
}

impl DemoControls {
    pub(crate) fn new(vendor: VendorKind) -> Self {
        let servers = [
            ("linear", "connected"),
            ("filesystem", "connected"),
            ("context7", "connected"),
            ("atlassian", "needs-auth"),
            ("postgres-reporting-replica-read-only", "failed"),
            ("browser", "pending"),
            ("figma", "disabled"),
        ];
        Self { vendor, servers: servers.iter().map(|(name, status)| McpServer::new(name, status)).collect() }
    }

    fn set(&mut self, name: &str, state: McpState) {
        if let Some(server) = self.servers.iter_mut().find(|s| s.name == name) {
            server.state = state;
        }
    }

    pub(crate) fn answer(&mut self, command: ControlsCommand) -> ControlsUpdate {
        let unsupported = || ControlFailure { code: "vendor.unsupported".into(), message: None };
        let supported = self.vendor != VendorKind::Agy;
        match command {
            ControlsCommand::ReadUsage { ticket, session_id } => {
                let result = supported.then(|| Box::new(usage(shown_percent()))).ok_or_else(unsupported);
                ControlsUpdate::Usage { ticket, session_id, result }
            }
            ControlsCommand::ReadMcp { ticket, session_id } => {
                let result = supported.then(|| self.servers.clone()).ok_or_else(unsupported);
                ControlsUpdate::Mcp { ticket, session_id, result }
            }
            ControlsCommand::Reconnect { ticket, session_id, name, .. } => {
                self.set(&name, McpState::Connected);
                ControlsUpdate::Written { ticket, session_id, result: Ok(()) }
            }
            ControlsCommand::Toggle { ticket, session_id, name, enabled, .. } => {
                self.set(&name, if enabled { McpState::Connected } else { McpState::Disabled });
                ControlsUpdate::Written { ticket, session_id, result: Ok(()) }
            }
            ControlsCommand::Authenticate { ticket, session_id, .. } => {
                let auth = McpAuth { url: "https://auth.example.com/authorize?client=demo".into(), callback_expected: true };
                ControlsUpdate::Auth { ticket, session_id, result: Ok(auth) }
            }
            ControlsCommand::SubmitCallback { ticket, session_id, name, .. } => {
                self.set(&name, McpState::Connected);
                ControlsUpdate::Written { ticket, session_id, result: Ok(()) }
            }
        }
    }
}

/// The share the demo's context is at: `FUGUE_DEMO_CONTEXT`, so the ring's warning can be seen; 42 without it.
fn shown_percent() -> u8 {
    std::env::var("FUGUE_DEMO_CONTEXT").ok().and_then(|v| v.parse().ok()).filter(|p| *p <= 100).unwrap_or(42)
}

fn usage(percent: u8) -> ContextUsage {
    let category = |name: &str, tokens, deferred| ContextCategory { name: name.into(), tokens, deferred };
    ContextUsage {
        model: "claude-sonnet-5-6".into(),
        used: 2_000 * u64::from(percent) + 200 * u64::from(percent == 42),
        window: 200_000,
        percent,
        categories: vec![
            category("System prompt", 3_100, false),
            category("System tools", 14_800, false),
            category("MCP tools", 9_400, true),
            category("Memory files", 2_300, false),
            category("Messages", 54_600, false),
        ],
        auto_compact_at: 160_000,
    }
}
