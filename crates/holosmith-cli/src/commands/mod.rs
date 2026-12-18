//! One module per command group. `main` only parses the command line and dispatches.

pub mod config;
pub mod container;
pub mod doctor;
pub mod drain;
pub mod image;
pub mod key;
pub mod project;
pub mod proxy;
pub mod pty;
pub mod version;
