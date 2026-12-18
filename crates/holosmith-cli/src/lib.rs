//! The host CLI role's library: the command line, the local commands and the modules they read.

pub use holosmith_broker::docker::cli as docker;
pub use holosmith_broker::{images, proxies};
pub use holosmith_controller::git::{backup, changes, deleter, merge, publish, worktree};
pub use holosmith_controller::projects::{projectimage, projects};
pub use holosmith_controller::session_host::{
    expiry, provisioner, quota, reconcile, stop, sweeper,
};
pub use holosmith_controller::state::{db, events, recording, schema, sessions};
pub use holosmith_controller::{
    VERSION, agent, archive, backend, busy, clock, container, disk, drain, egress, exit, fake_pi,
    http, identity, key, keyproxy, logging, mcpproxy, pinned, pins, progress, projectfile, pty,
    relay, runtime, selftest, serve, tool, tunnel, version, web,
};
pub use holosmith_core::device;

pub mod cli;
pub mod commands;
pub mod config;
pub mod doctor;
pub mod host;
pub mod imagebuild;
pub mod preflight;
