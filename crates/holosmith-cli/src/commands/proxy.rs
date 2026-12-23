//! `holosmith proxy egress|key|mcp|pinned|tls`: the proxy role's commands, exposed on the CLI binary.

pub use holosmith_proxy::commands::{
    KeyedProxyArgs, PinnedArgs, ProxyArgs, TlsArgs, run, run_key, run_mcp, run_pinned, run_tls,
};
