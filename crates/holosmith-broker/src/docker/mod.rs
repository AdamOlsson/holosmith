//! The Docker port at the broker seam: the real host adapter and the in-memory fake.
//!
//! `cli::Docker` is the one implementation of the host `docker` CLI calls; it implements the [`Docker`] port below and
//! is re-exported as the controller role's `Docker`. `FakeDocker` records and simulates the same operations for policy
//! and container tests without a daemon.

pub mod cli;
pub mod fake;

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

pub use cli::{AttemptReport, Docker as HostDocker};
pub use fake::{DockerCall, FakeDocker};

/// Why a host Docker call failed. Its sentence is internal and never reaches a broker reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerError {
    pub operation: &'static str,
    pub sentence: String,
}

impl DockerError {
    pub fn new(operation: &'static str, sentence: impl Into<String>) -> Self {
        Self {
            operation,
            sentence: sentence.into(),
        }
    }
}

impl fmt::Display for DockerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "docker {}: {}", self.operation, self.sentence)
    }
}

impl std::error::Error for DockerError {}

/// One attached container process, as the broker keeps it for a stream connection.
pub struct AttachedProcess {
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Box<dyn Read + Send>,
    pub wait: Box<dyn FnOnce() -> Result<i32, DockerError> + Send>,
}

/// A container's existence and running state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ContainerState {
    pub exists: bool,
    pub running: bool,
}

/// One completed bounded one-shot container run: its exit code and a bounded combined output tail.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OneshotRun {
    pub code: i32,
    pub output: String,
}

/// What one image build is handed as its context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildSource {
    Archive(Vec<u8>),
    Directory { recipe: PathBuf, context: PathBuf },
}

/// One image build the host adapter translates to `docker build`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildImageRequest {
    pub tag: String,
    pub source: BuildSource,
    pub build_args: Vec<(String, String)>,
    pub no_cache: bool,
    /// Whether the request asks for the classic builder's `--force-rm` flag.
    pub force_rm: bool,
    /// Full `--cache-from` option values, in argument order.
    pub cache_from: Vec<String>,
    /// The `--cache-to` option value, when the build exports a local cache.
    pub cache_to: Option<String>,
    pub log: Option<PathBuf>,
    pub timeout: Duration,
}

/// A build's captured answer: whether it succeeded and the log text it produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildImageAnswer {
    pub success: bool,
    pub text: String,
}

/// The host Docker operations the broker needs, as a port.
///
/// The trait is the adapter seam: `HostDocker` spawns the `docker` CLI against the host socket and `FakeDocker`
/// records and simulates the same operations for policy and container tests.
pub trait Docker: Send + Sync {
    /// Ask the daemon whether it answers `GET /_ping`, without composing a container.
    fn ping(&self) -> Result<(), DockerError>;
    fn create_container(&self, name: &str, run_args: &[String]) -> Result<(), DockerError>;
    fn start_container(&self, name: &str) -> Result<(), DockerError>;
    /// Start an existing container with its stdio attached to the returned process handles.
    fn start_attached(&self, name: &str) -> Result<AttachedProcess, DockerError>;
    /// Ask an image's `pi --version` in a network-free ephemeral container.
    fn image_pi_version(&self, image: &str) -> Result<String, DockerError>;
    /// Ask an image whether it carries the delegation extension.
    fn image_has_subagents(&self, image: &str) -> Result<bool, DockerError>;
    /// Run the network self-test probe container and return its report.
    fn self_test_probe(
        &self,
        network: &str,
        image: &str,
        scripts: &str,
        targets: &[String],
        timeout: Duration,
    ) -> Result<Option<crate::docker::AttemptReport>, DockerError>;
    fn remove_container(&self, name: &str) -> Result<bool, DockerError>;
    fn stop_container(&self, name: &str) -> Result<bool, DockerError>;
    fn container_state(&self, name: &str) -> Result<ContainerState, DockerError>;
    fn list_containers(&self, prefix: &str) -> Result<Vec<String>, DockerError>;
    fn create_network(&self, name: &str, internal: bool) -> Result<(), DockerError>;
    fn remove_network(&self, name: &str) -> Result<bool, DockerError>;
    fn network_exists(&self, name: &str) -> Result<bool, DockerError>;
    fn join_network(&self, network: &str, container: &str, alias: &str) -> Result<(), DockerError>;
    fn leave_network(&self, network: &str, container: &str) -> Result<bool, DockerError>;
    fn list_networks(&self, prefix: &str) -> Result<Vec<String>, DockerError>;
    fn network_gateway(&self, name: &str) -> Result<Option<String>, DockerError>;
    fn image_exists(&self, image: &str) -> Result<bool, DockerError>;
    fn image_labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, DockerError>;
    fn image_arch(&self) -> Result<String, DockerError>;
    fn build_image(&self, request: &BuildImageRequest) -> Result<BuildImageAnswer, DockerError>;
    fn run_detached(
        &self,
        name: &str,
        arguments: &[String],
        timeout: Duration,
    ) -> Result<(), DockerError>;
    /// Run one trusted ephemeral helper container to completion under a bound, answering its trimmed stdout.
    fn run_ephemeral(&self, arguments: &[String], timeout: Duration)
    -> Result<String, DockerError>;
    /// Run one container to completion under a bound, answering its exit code and bounded combined output tail.
    ///
    /// `Ok(None)` means the bound expired and the child was killed; a non-zero exit is still `Ok(Some(_))`.
    fn run_oneshot(
        &self,
        arguments: &[String],
        timeout: Duration,
    ) -> Result<Option<OneshotRun>, DockerError>;
    /// The host runtimes the daemon offers (`docker info`'s `.Runtimes` keys).
    fn runtimes(&self) -> Result<Vec<String>, DockerError>;
    /// Whether a device path is present on this host, where the daemon can see it.
    fn device_present(&self, path: &std::path::Path) -> bool;
}
