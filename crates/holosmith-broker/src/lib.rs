//! The broker role: the only holder of the Docker host socket, behind one semantic interface.
//!
//! Callers send [`holosmith_core::broker_protocol::Request`] values over a Unix socket or directly to
//! [`Broker::handle`]. The broker validates every request through the pure [`policy`] module, composes any container
//! argument vector from the shared core values in [`containers`], and only then asks the [`docker::Docker`] port to
//! act. `HostDocker` is the real host adapter and `FakeDocker` is the in-memory adapter policy and container tests
//! drive without a daemon.

pub mod containers;
pub mod docker;
pub mod healthcheck;
pub mod images;
pub mod policy;
pub mod progress;
pub mod proxies;
pub mod selftest;
pub mod server;
pub mod settings;
pub mod worktree_owner;

pub use server::Broker;
pub use settings::Settings;
