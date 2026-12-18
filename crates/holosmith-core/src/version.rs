//! The version this build reports, read from `VERSION` at the repository root by the core
//! library's build script.

/// The version this build reports.
///
/// **`VERSION` at the repository root is the only copy of it.** The build script in this crate reads that file and
/// puts it here, so a bump is one line and one commit — and, because the value is in no manifest, it is in no
/// `Cargo.lock` either: `scripts/check-crate-set.sh` digests that lock, and a version living in it would make every
/// bump read as a stale project image. Nothing in this workspace may read Cargo's `CARGO_PKG_VERSION`, which answers
/// the placeholder that `Cargo.toml`'s `[workspace.package]` carries.
pub const VERSION: &str = env!("HOLOSMITH_VERSION");

/// `holosmith-base:<version>`: the generic session image a project extends.
pub fn base_image() -> String {
    format!("holosmith-base:{}", crate::VERSION)
}

/// `holosmith-base:<version>` for a specific release version.
pub fn base_image_of(version: &str) -> String {
    format!("holosmith-base:{version}")
}
