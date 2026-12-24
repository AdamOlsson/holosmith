//! The proxy role's library: the egress, key, MCP, pinned-source and TLS proxies, the local dictation service,
//! and the key store the keyed proxies spend.

pub use holosmith_core::config;
pub use holosmith_core::container;

pub mod commands;
pub mod dictation;
pub mod egress;
pub mod key;
pub mod keyproxy;
pub mod logging;
pub mod mcpproxy;
pub mod pinned;
pub mod relay;
pub(crate) mod tls;
pub mod tool;
pub mod tunnel;
