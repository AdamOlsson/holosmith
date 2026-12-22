//! Pure broker policy: validate every semantic request before any Docker call.
//!
//! The modules here take typed requests and machine [`crate::settings::Settings`] and answer a [`Refusal`] with a
//! stable code and an operator sentence. They never run a command, read Docker output or build an argument vector.

pub mod companion;
pub mod devices;
pub mod images;
pub mod mounts;
#[path = "mounts-whitelist.rs"]
pub mod mounts_whitelist;
pub mod networks;
pub mod retrospect;
pub mod runtimes;
pub mod session;
pub mod storage;
pub mod update;
pub mod worktree;

/// A policy refusal: a stable machine code and a sentence for an operator, never Docker stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub sentence: String,
    /// The pinned download a failed build classified, when any: carried to the caller's session row.
    pub fetch: Option<String>,
}

impl Refusal {
    pub fn new(code: &'static str, sentence: impl Into<String>) -> Self {
        Self {
            code,
            sentence: sentence.into(),
            fetch: None,
        }
    }

    pub fn with_fetch(mut self, fetch: Option<String>) -> Self {
        self.fetch = fetch;
        self
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.sentence)
    }
}

impl std::error::Error for Refusal {}

impl From<holosmith_core::runtime::CatalogError> for Refusal {
    fn from(error: holosmith_core::runtime::CatalogError) -> Self {
        Self::new(error.code, error.sentence)
    }
}
