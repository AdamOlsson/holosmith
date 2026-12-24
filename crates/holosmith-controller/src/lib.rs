//! The controller's library: serving the API and app, session state, host git operations and the
//! broker-backed session backend.

/// The version this build reports, from the shared core library's one reader of `VERSION`.
pub use holosmith_core::VERSION;
pub use holosmith_core::config;
pub use holosmith_core::{identity, pins, runtime};

pub use holosmith_proxy::{egress, key, keyproxy, logging, mcpproxy, pinned, relay, tool, tunnel};
pub use holosmith_session::{fake_pi, pty};

pub mod agent;
pub mod archive;
pub mod backend;
pub mod broker_client;
pub mod busy;
pub mod clock;
pub mod commands;
pub mod container;
pub mod dictation;
pub mod disk;
pub mod drain;
pub mod exit;
pub mod git;
pub mod http;
pub mod images;
pub mod preflight;
pub mod progress;
pub mod projectfile;
pub mod projects;
pub mod retrospect;
pub mod selftest;
pub mod serve;
pub mod session_host;
#[cfg(test)]
mod sql;
pub mod state;
pub mod update;
pub mod version;
pub mod web;
