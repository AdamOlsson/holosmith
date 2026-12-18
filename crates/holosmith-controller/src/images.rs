//! The controller's image vocabulary: failure classification and a file digest.
//!
//! The broker owns the image recipes and the Docker build engine; the controller only carries the row's `Fetch`
//! class and a digest for its artifact placement check.

use std::path::Path;

pub use holosmith_broker::images::{BuildError, Fetch};

/// Lowercase SHA-256 of a file's bytes.
pub fn digest(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(holosmith_core::hash::hex(&holosmith_core::hash::sha256(
        &bytes,
    )))
}
