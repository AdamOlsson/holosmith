//! `holosmith proxy egress|key|mcp|pinned`: the proxy role's commands, exposed on the CLI binary.

pub use holosmith_proxy::commands::{
    KeyedProxyArgs, PinnedArgs, ProxyArgs, run, run_key, run_mcp, run_pinned,
};
