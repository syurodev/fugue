//! Purpose: Skeleton MCP stdio bridge crate isolating `rmcp` behind a Fugue-owned boundary for FUG-569.
//! Owner: Fugue core maintainers (FUG-567).
//! Callers: Future MCP stdio server entrypoint (FUG-569).

/// Static bridge metadata exposed while the stdio server is implemented in FUG-569.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeConfig {
    /// Human-readable server name announced during MCP initialization.
    pub server_name: String,
    /// Protocol-facing version string.
    pub server_version: String,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self { server_name: "fugue-mcp-bridge".to_string(), server_version: env!("CARGO_PKG_VERSION").to_string() }
    }
}

/// Returns the crate version string for diagnostics.
pub fn bridge_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_and_version() {
        let cfg = BridgeConfig::default();
        assert_eq!(cfg.server_name, "fugue-mcp-bridge");
        assert_eq!(cfg.server_version, bridge_version());
        let _ = std::any::type_name::<rmcp::model::ProtocolVersion>();
    }
}
