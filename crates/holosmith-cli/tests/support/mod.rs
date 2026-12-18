//! The shared test harness from the controller crate, available beside CLI integration tests.

#[path = "../../../holosmith-controller/tests/support/mod.rs"]
mod shared;
pub use shared::*;
