//! Logical runtime names and the machine's mapping to host Docker runtimes.
//!
//! The catalog itself lives in `holosmith_core::runtime` so the broker, doctor and image resolution share one
//! spelling. This module adds the broker's policy view: a refusal-typed resolution and the adapter seam a request
//! uses to ask the daemon which host runtimes it offers.

pub use holosmith_core::runtime::{RuntimeCatalog, RuntimeName, RuntimeRef};

use super::Refusal;

/// The runtime list a request validates against, supplied by the broker's Docker adapter (or a fake in tests).
pub trait RuntimeAvailability {
    /// Host runtime names the daemon reports, or a refusal when the daemon could not be asked.
    fn runtimes(&self) -> Result<Vec<String>, Refusal>;
}

/// Resolve a logical runtime and require `probe`'s daemon to offer its host runtime.
pub fn resolve_available(
    catalog: &RuntimeCatalog,
    requested: Option<&str>,
    probe: &dyn RuntimeAvailability,
) -> Result<RuntimeRef, Refusal> {
    catalog.resolve(requested)?;
    let available = probe.runtimes()?;
    catalog
        .resolve_available(requested, &available)
        .map_err(Refusal::from)
}
