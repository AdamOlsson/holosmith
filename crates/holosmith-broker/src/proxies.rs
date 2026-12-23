//! The four session proxy containers' fixed names, aliases and ports.

use holosmith_core::broker_protocol::ProxyKind;
use holosmith_proxy::{key, mcpproxy, pinned};

pub const EGRESS_PROXY_NAME: &str = holosmith_core::container::PROXY_NAME;
pub const EGRESS_PROXY_ALIAS: &str = holosmith_core::container::PROXY_ALIAS;
pub const EGRESS_PROXY_PORT: u16 = holosmith_core::container::PROXY_PORT;
pub const KEY_PROXY_NAME: &str = key::KEY_PROXY_NAME;
pub const KEY_PROXY_ALIAS: &str = key::KEY_PROXY_ALIAS;
pub const KEY_PROXY_PORT: u16 = key::KEY_PROXY_PORT;
pub const MCP_PROXY_NAME: &str = mcpproxy::MCP_PROXY_NAME;
pub const MCP_PROXY_ALIAS: &str = mcpproxy::MCP_PROXY_ALIAS;
pub const MCP_PROXY_PORT: u16 = mcpproxy::MCP_PROXY_PORT;
pub const PINNED_PROXY_NAME: &str = pinned::PINNED_PROXY_NAME;
pub const PINNED_PROXY_ALIAS: &str = pinned::PINNED_PROXY_ALIAS;
pub const PINNED_PROXY_PORT: u16 = pinned::PORT;

/// The fixed container name for `kind`.
pub fn proxy_name(kind: ProxyKind) -> &'static str {
    match kind {
        ProxyKind::Egress => EGRESS_PROXY_NAME,
        ProxyKind::Key => KEY_PROXY_NAME,
        ProxyKind::Mcp => MCP_PROXY_NAME,
        ProxyKind::Pinned => PINNED_PROXY_NAME,
    }
}

/// The fixed network alias a session's container resolves `kind` by.
pub fn proxy_alias(kind: ProxyKind) -> &'static str {
    match kind {
        ProxyKind::Egress => EGRESS_PROXY_ALIAS,
        ProxyKind::Key => KEY_PROXY_ALIAS,
        ProxyKind::Mcp => MCP_PROXY_ALIAS,
        ProxyKind::Pinned => PINNED_PROXY_ALIAS,
    }
}

/// The four session proxies' fixed container names, in the order `[egress, key, mcp, pinned]`.
pub fn names() -> [&'static str; 4] {
    [
        EGRESS_PROXY_NAME,
        KEY_PROXY_NAME,
        MCP_PROXY_NAME,
        PINNED_PROXY_NAME,
    ]
}
