//! Shared domain rules, configuration and wire types for every Holosmith binary.
//!
//! This crate is pure computation and shared data: no binary's process lifecycle, no Docker calls and no
//! unsafe code. Each module names one domain idea so the controller, broker, proxies, session helper and
//! CLI read the same rules rather than keeping copies.

pub const VERSION: &str = version::VERSION;

pub mod broker_protocol;
pub mod companion;
pub mod config;
pub mod container;
pub mod device;
pub mod dictation;
pub mod hash;
pub mod identity;
pub mod pins;
pub mod project;
pub mod pty_protocol;
pub mod retrospect;
pub mod runtime;
pub mod storage;
pub mod version;
