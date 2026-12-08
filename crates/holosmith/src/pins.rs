//! The one place the pinned values live: `pins/pi.txt`, `pins/rust.txt` and `pins/subagents.txt`, embedded at
//! compile time.

/// `pins/pi.txt` exactly as stored, including the newline a text file ends with.
const PI_FILE: &str = include_str!("../../../pins/pi.txt");

/// `pins/rust.txt` exactly as stored, including the newline a text file ends with.
const RUST_FILE: &str = include_str!("../../../pins/rust.txt");

/// `pins/subagents.txt` exactly as stored, including the newline a text file ends with.
const SUBAGENTS_FILE: &str = include_str!("../../../pins/subagents.txt");

/// The pinned pi version, as `version` and later `doctor` report it.
pub fn pi_version() -> &'static str {
    PI_FILE.trim()
}

/// The pinned rust base's **whole reference** — the tag and the digest in one value — which every recipe with a rust
/// stage takes as `HOLOSMITH_RUST_IMAGE` (ADR-0118).
///
/// The whole reference rather than the tag alone, because Docker resolves `rust:tag@sha256:…` by the **digest** and
/// ignores the tag: a pin holding only a version could build from one image while claiming another, and nothing would
/// notice. One value in one file cannot drift from itself, and a bump is that one edit.
pub fn rust_image() -> &'static str {
    RUST_FILE.trim()
}

/// The pinned `pi-subagents` version: the delegation extension the base image installs, which every session's
/// launch line loads.
///
/// A pin like pi's, and for the same reason: the extension a session runs is a fact this build asserts — the launch
/// line names the package's directory in the image — so the version the image holds has to be one the builder of the
/// image and this binary agree on. It arrives in the recipe as `HOLOSMITH_SUBAGENTS_VERSION`, which is the one build
/// argument a product image takes that no `LABEL` writes (ADR-0115): the version changes what the image holds, so it
/// is declared above the `RUN` that spends it, and nothing reads it back as a label.
pub fn subagents_version() -> &'static str {
    SUBAGENTS_FILE.trim()
}
