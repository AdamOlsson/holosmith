//! What this run is, as opposed to what the machine is configured to be: the backend for
//! this invocation, and when the process started (ADR-0006's line between the two).
//!
//! A `Runtime` is never serialised, never read from the config file and never part of the
//! health payload: item 10's `--backend stub` picks the backend for one run, and the file
//! stays the one source of truth for the machine's settings.
//!
//! [`Backend`] is the one type both halves name: the controller resolves `--backend` over the config
//! file's `backend` key and then builds a `Runtime` from it (ADR-0015), so a run's choice
//! and the machine's setting are the same word rather than two.

use std::collections::BTreeMap;
use std::time::Instant;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// Which backend executes sessions. `stub` is opt-in (ADR-0001), so the default is Docker.
///
/// Two spellings reach this enum and both are pinned by a test: the clap value name (what
/// `--backend` accepts) and the config file's string (what `backend` holds). Both are the
/// lowercase word [`Self::as_str`] prints, so an operator never has to guess a third.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[value(rename_all = "lower")]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// The in-process stub backend: no Docker, no containers.
    Stub,
    #[default]
    Docker,
}

impl Backend {
    /// Every backend, so the config's setter, the clap value list and the tests read one list
    /// rather than three copies of two enum variants.
    pub const ALL: [Backend; 2] = [Backend::Stub, Backend::Docker];

    /// The word the startup line and a log line print.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stub => "stub",
            Self::Docker => "docker",
        }
    }
}

impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// This run: the backend it chose, and the instant it started.
#[derive(Debug, Clone, Copy)]
pub struct Runtime {
    pub backend: Backend,
    started_at: Instant,
}

impl Runtime {
    /// A run that started now on `backend`.
    pub fn started(backend: Backend) -> Self {
        Self {
            backend,
            started_at: Instant::now(),
        }
    }

    /// Whole seconds since this run started.
    pub fn uptime_s(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}

/// The logical runtime name a session or companion gets when its declaration names none.
pub const DEFAULT_RUNTIME: &str = "runc";

/// The host Docker runtime that gives a session its own user namespace and inner Docker daemon.
///
/// A project asks for it through a logical name mapped in the machine's `[runtimes]` catalogue; the broker treats
/// this host runtime as the one that needs `session-init` inside the container to start the inner daemon and drop the
/// agent to the host worktree's uid.
pub const SYSBOX_RUNTIME: &str = "sysbox-runc";

/// A refusal from one of the machine's catalogues: a stable code and a sentence for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
    pub code: &'static str,
    pub sentence: String,
}

impl CatalogError {
    pub fn new(code: &'static str, sentence: impl Into<String>) -> Self {
        Self {
            code,
            sentence: sentence.into(),
        }
    }
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.sentence)
    }
}

impl std::error::Error for CatalogError {}

/// Why a host runtime name is not one Docker accepts, or `None` when it is.
///
/// Docker runtime names are identifiers such as `runc`, `sysbox-runc` or `io.containerd.runc.v2`: a letter or digit,
/// then letters, digits, `.`, `_` or `-`. A path, whitespace or shell punctuation is refused before it can become a
/// `--runtime` argument.
pub fn host_runtime_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("must not be empty".to_string());
    }
    if name.len() > 128 {
        return Some(format!("{name:?} must be at most 128 characters"));
    }
    let mut bytes = name.bytes();
    let first_ok = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric());
    let rest_ok =
        bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if first_ok && rest_ok {
        None
    } else {
        Some(format!(
            "{name:?} must be a Docker runtime name: letters, digits, `.`, `_` or `-`, starting with a letter or digit"
        ))
    }
}

/// One resolved runtime: the project's logical name and the host runtime Docker receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeRef {
    pub logical: RuntimeName,
    pub host: String,
}

impl Default for RuntimeRef {
    fn default() -> Self {
        Self {
            logical: RuntimeName::default(),
            host: DEFAULT_RUNTIME.to_string(),
        }
    }
}

impl RuntimeRef {
    /// Whether Docker runs this session in Sysbox's system-container runtime.
    pub fn is_sysbox(&self) -> bool {
        self.host == SYSBOX_RUNTIME
    }
}

/// The machine's catalogue of logical runtime names, built from `[runtimes]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCatalog {
    mappings: BTreeMap<String, String>,
}

impl Default for RuntimeCatalog {
    fn default() -> Self {
        Self::new().with(DEFAULT_RUNTIME, DEFAULT_RUNTIME)
    }
}

impl RuntimeCatalog {
    pub fn new() -> Self {
        Self {
            mappings: BTreeMap::new(),
        }
    }

    /// Build the catalogue from the machine config, keeping the built-in `runc` default available.
    pub fn from_config(config: &crate::config::Config) -> Self {
        let mut catalog = Self::default();
        for (logical, host) in &config.runtimes {
            catalog
                .mappings
                .insert(logical.as_str().to_string(), host.clone());
        }
        catalog
    }

    /// Add one logical-to-host mapping. A later mapping with the same logical name replaces the earlier one.
    pub fn with(mut self, logical: impl Into<String>, host: impl Into<String>) -> Self {
        self.mappings.insert(logical.into(), host.into());
        self
    }

    /// Resolve a requested logical runtime, or the default runtime when the declaration names none.
    pub fn resolve(&self, requested: Option<&str>) -> Result<RuntimeRef, CatalogError> {
        let logical = match requested {
            None => RuntimeName::parse(DEFAULT_RUNTIME)
                .map_err(|error| CatalogError::new("invalid_runtime", error))?,
            Some(name) => RuntimeName::parse(name)
                .map_err(|error| CatalogError::new("invalid_runtime", error))?,
        };
        let Some(host) = self.mappings.get(logical.as_str()) else {
            let available = self
                .mappings
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(CatalogError::new(
                "unknown_runtime",
                format!(
                    "the runtime `{}` is not mapped on this machine (known runtimes: {available}); add it under [runtimes]",
                    logical.as_str()
                ),
            ));
        };
        if let Some(problem) = host_runtime_problem(host) {
            return Err(CatalogError::new(
                "invalid_runtime",
                format!(
                    "the runtime `{}` maps to {host:?}, which {problem}",
                    logical.as_str()
                ),
            ));
        }
        Ok(RuntimeRef {
            logical,
            host: host.clone(),
        })
    }

    /// Resolve a requested logical runtime and require the host Docker daemon to offer it.
    pub fn resolve_available(
        &self,
        requested: Option<&str>,
        available: &[String],
    ) -> Result<RuntimeRef, CatalogError> {
        let resolved = self.resolve(requested)?;
        if available.iter().any(|name| name == &resolved.host) {
            return Ok(resolved);
        }
        let offered = if available.is_empty() {
            "none".to_string()
        } else {
            available.join(", ")
        };
        Err(CatalogError::new(
            "runtime_unavailable",
            format!(
                "the runtime `{}` maps to `{}`, which this Docker daemon does not offer (available runtimes: {offered})",
                resolved.logical.as_str(),
                resolved.host
            ),
        ))
    }

    /// The logical names this catalogue maps, sorted.
    pub fn logical_names(&self) -> impl Iterator<Item = &str> {
        self.mappings.keys().map(String::as_str)
    }

    /// The host runtime a logical name maps to, if any.
    pub fn host_of(&self, logical: &str) -> Option<&str> {
        self.mappings.get(logical).map(String::as_str)
    }
}

/// A logical container runtime name, as a project file declares it.
///
/// A logical name is a project's request, not a host runtime binary: the machine's catalogue maps it to a Docker
/// runtime (see the deployment configuration). It is lowercase ASCII letters, digits, `-` and `_`, starting with a
/// lowercase letter, at most 64 characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RuntimeName(String);

impl Default for RuntimeName {
    fn default() -> Self {
        Self(DEFAULT_RUNTIME.to_string())
    }
}

impl RuntimeName {
    /// Parse and validate a logical runtime name.
    pub fn parse(name: &str) -> Result<Self, String> {
        crate::project::logical_name_problem("runtime", name)
            .map_or_else(|| Ok(Self(name.to_string())), Err)
    }

    /// The name as written in a project file.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for RuntimeName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_defaults_to_docker() {
        assert_eq!(Backend::default(), Backend::Docker);
        assert_eq!(Backend::default().as_str(), "docker");
    }

    #[test]
    fn the_two_backends_parse_and_print_the_same_word() {
        assert_eq!(Backend::ALL.len(), 2, "ALL missed a backend");
        for (word, backend) in [("stub", Backend::Stub), ("docker", Backend::Docker)] {
            assert_eq!(
                Backend::from_str(word, true).expect("both backends are value-enum names"),
                backend
            );
            assert_eq!(backend.as_str(), word);
        }
    }

    #[test]
    fn the_config_file_spells_a_backend_the_same_word_the_flag_does() {
        // The config key and `--backend` must not be two vocabularies: a `backend = "Stub"` in the
        // file would otherwise be a value the flag refuses.
        for backend in Backend::ALL {
            let text = format!("\"{}\"", backend.as_str());
            assert_eq!(
                serde_json::to_string(&backend).expect("a backend is one JSON string"),
                text
            );
            let parsed: Backend =
                serde_json::from_str(&text).expect("the word it prints is the word it reads");
            assert_eq!(parsed, backend);
        }
    }

    #[test]
    fn a_runtime_starts_at_zero_and_carries_its_backend() {
        let runtime = Runtime::started(Backend::Stub);
        assert_eq!(runtime.backend.as_str(), "stub");
        assert_eq!(runtime.uptime_s(), 0);
    }
}

#[cfg(test)]
mod logical_runtime_tests {
    use super::*;

    #[test]
    fn a_logical_runtime_name_parses_and_prints_itself() {
        let name = RuntimeName::parse("sysbox").expect("a lowercase logical name is valid");
        assert_eq!(name.as_str(), "sysbox");
        assert_eq!(name.to_string(), "sysbox");
        assert_eq!(DEFAULT_RUNTIME, "runc");
    }

    #[test]
    fn a_logical_runtime_name_refuses_empty_uppercase_spaces_and_paths() {
        for bad in ["", "Sysbox", "a b", "../runc", "-runc", "run:c"] {
            let error = RuntimeName::parse(bad).expect_err(bad);
            assert!(error.contains("runtime"), "{error}");
        }
    }

    #[test]
    fn the_catalog_defaults_to_runc_and_resolves_logical_names_against_available_runtimes() {
        let catalog = RuntimeCatalog::default().with("sysbox", "sysbox-runc");
        assert_eq!(catalog.resolve(None).expect("default").host, "runc");
        let resolved = catalog
            .resolve_available(
                Some("sysbox"),
                &["runc".to_string(), "sysbox-runc".to_string()],
            )
            .expect("mapped and offered");
        assert_eq!(resolved.logical.as_str(), "sysbox");
        assert_eq!(resolved.host, "sysbox-runc");
        assert!(resolved.is_sysbox());
        assert!(!catalog.resolve(None).expect("default").is_sysbox());

        let unknown = catalog.resolve(Some("gpu")).expect_err("unmapped");
        assert_eq!(unknown.code, "unknown_runtime");
        assert!(
            unknown.sentence.contains("runtimes"),
            "{}",
            unknown.sentence
        );

        let unavailable = catalog
            .resolve_available(Some("sysbox"), &["runc".to_string()])
            .expect_err("daemon does not offer it");
        assert_eq!(unavailable.code, "runtime_unavailable");
        assert!(unavailable.sentence.contains("sysbox-runc"));
        assert!(unavailable.sentence.contains("runc"));
    }

    #[test]
    fn a_host_runtime_name_must_be_a_docker_runtime_identifier() {
        for good in ["runc", "sysbox-runc", "io.containerd.runc.v2"] {
            assert_eq!(host_runtime_problem(good), None, "{good}");
        }
        for bad in [
            "",
            "a b",
            "/usr/bin/runc",
            "../runc",
            "--runtime",
            "runc
",
        ] {
            assert!(host_runtime_problem(bad).is_some(), "{bad:?}");
        }
    }
}
