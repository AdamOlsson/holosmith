//! `doctor`: whether this deployed stack is fit to run sessions.
//!
//! The command is two depths of **one list**: `doctor --quick` reports the composed environment's checks, and
//! `doctor --full` adds the egress self-test (whose bare probe **is** the network-off probe, ADR-0044/ADR-0046),
//! the fixed Compose proxy services' state, the pi version and labels of the image `base_image` names, the
//! controller's `/api/health`, one line per tool row saying whether the key this machine stores for it still answers
//! ([`tool_key`], ADR-0101), and one line saying whether this machine's Linear configuration has a key to spend at
//! all ([`linear`], ADR-0157). Both depths end with one line per project saying which image its sessions run
//! ([`project_images`], ADR-0123).
//!
//! Three rules hold the design together:
//!
//! - **The preflight's three checks are reused, not re-implemented.** They are [`crate::preflight`]'s report,
//!   printed here; the controller refuses on the same sentences (ADR-0028).
//! - **Only a failure changes the exit code.** An [`Outcome::Unknown`] is "this check did not produce a verdict
//!   about whether the controller may run here", and its sentence says what was missing and what does need it. That
//!   is ADR-0044's rule for the self-test, applied to any check the deployed environment cannot measure (ADR-0054). The tool-key check leans on it again: a host that
//!   answered 404, a TLS client that could not start and a machine with no key stored are all "not measured",
//!   and only a 401 or a 403 is a failure. The `linear` check is the one failure that is a **missing** value rather
//!   than a refused one: a mode a session is configured with and no key at all is a machine doing something it cannot
//!   do, so it is measured and it fails (ADR-0157). An [`Outcome::Information`] is the fourth word and not a third
//!   verdict: it is a fact an operator is better off knowing — a project whose sessions have no compiler — printed
//!   without claiming anything about whether the machine may run (ADR-0123).
//! - **`doctor` starts nothing that outlives it.** The self-test removes its own network and probe container,
//!   the image question is a `docker run --rm --network none`, and the proxies are *read*, not started. It writes
//!   nothing: the contract is the exit code and one actionable line per failure.
//!
//! The one check that is a measurement rather than a question is [`merge`] — V2's "`git merge-tree --write-tree`
//! exits 0 for a clean merge and 1 with paths for a conflict" — and it runs on a throwaway repository under
//! `std::env::temp_dir()`, which is the only way to answer it without owning a project.

pub mod device;
pub mod resources;
pub mod runtime;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use holosmith_core::dictation::{DictationBackend, DictationStatus};

use crate::agent;
use crate::config::{Config, LinearMcp};
use crate::container::PROXY_ALIAS;
use crate::db;
use crate::docker::Docker;
use crate::images::{Expectation, Kind};
use crate::key::{self, KEY_PROXY_ALIAS, Store, Tool};
use crate::mcpproxy::{self, Probe};
use crate::preflight::{self, Check, Finding, Outcome};
use crate::proxies;
use crate::schema;
use crate::selftest;

/// The three files the merge trial writes, so the cleanup is a directory and not a list.
const MERGE_FILE: &str = "base.txt";
const MERGE_ADDED: &str = "added.txt";

/// How much of the report the operator asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    /// The composed environment checks: no container or network probe beyond the daemon's own questions.
    Quick,
    /// Everything `Quick` has, plus the self-test, the proxies, the image's pi version and the controller's health.
    Full,
}

impl Depth {
    /// The word the report's header prints.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Full => "full",
        }
    }
}

impl std::fmt::Display for Depth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The external programs the checks read, as a seam.
///
/// [`preflight::Tools`] is embedded rather than copied, because the controller's startup checks are the same three:
/// one list of shims, one behaviour. The host process seam answers the Compose plugin question over the same
/// process adapter, so a test points it at what it wrote.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    pub preflight: preflight::Tools,
    /// Host process checks: Compose plugin, over the same process seam a test can stand in for.
    pub host: crate::host::HostChecks,
}

/// The machine questions `--full` asks that need a daemon, as a seam — the [`preflight::Tools`] idea applied to
/// the three things a test cannot own.
///
/// [`Docker`] is the only production implementation. The self-test joins it rather than being re-run: it already
/// takes a `Runner`, and `Docker` implements that too, so `doctor` calls the shipped entry point.
pub trait Machine {
    /// Whether a container by this name is running (`Docker::running`).
    fn running(&self, name: &str) -> bool;

    /// The pi version an image runs (`agent::version_of`): the image's own `pi --version` in a `--rm` container
    /// with no network.
    fn image_pi(&self, image: &str) -> Result<String, String>;

    /// The `org.holosmith.*` labels an image carries: `Ok(Some(map))` when it is there, `Ok(None)` when it is not.
    ///
    /// The same read [`crate::images::read`] makes, reached through [`crate::images::Images`]'s `Docker` impl
    /// rather than through a second copy of the `docker image inspect` call — one reader, so a label comparison and
    /// this check cannot disagree about what an image says.
    fn image_labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String>;

    /// The network self-test, whose bare probe is the network-off probe (ADR-0044/ADR-0046).
    ///
    /// The names are the fixed deployment names ([`selftest::Names::fixed`]).
    fn selftest(&self, names: &selftest::Names, image: &str) -> selftest::Outcome;

    /// Whether an image is on the daemon ([`Docker::image_exists`]).
    ///
    /// The whole currency question for a project's image, and the reason no label is read: the tag is a content
    /// address over the project's recipe and the base image's tag ([`crate::projectimage`]), so "is that tag there"
    /// is the answer and an absent one is an ordinary "not built yet" rather than an error.
    fn image_exists(&self, image: &str) -> bool;

    /// The host Docker runtimes the daemon offers. A test fake that does not override it answers "not asked".
    fn runtimes(&self) -> Result<Vec<String>, String> {
        Err("the runtime list was not asked".to_string())
    }

    /// Whether a device path is present on this host; the default is the real host filesystem.
    fn device_present(&self, path: &Path) -> bool {
        path.exists()
    }
}

impl Machine for Docker {
    fn running(&self, name: &str) -> bool {
        Docker::running(self, name)
    }

    fn image_pi(&self, image: &str) -> Result<String, String> {
        <Docker as holosmith_broker::docker::Docker>::image_pi_version(self, image)
            .map_err(|error| error.to_string())
    }

    fn image_labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
        <Docker as crate::images::Images>::labels(self, image)
    }

    fn selftest(&self, names: &selftest::Names, image: &str) -> selftest::Outcome {
        selftest::run_with(&BrokerRunner(self.clone()), names, image)
    }

    fn image_exists(&self, image: &str) -> bool {
        Docker::image_exists(self, image).unwrap_or(false)
    }

    fn runtimes(&self) -> Result<Vec<String>, String> {
        Docker::runtimes(self).map_err(|error| error.to_string())
    }

    fn device_present(&self, path: &Path) -> bool {
        Docker::device_present(self, path)
    }
}

/// A wrapper so the CLI can implement the controller's self-test runner for the broker's Docker adapter.
#[derive(Clone)]
struct BrokerRunner(Docker);

impl selftest::Runner for BrokerRunner {
    fn create_network(&self, name: &str) -> Result<(), String> {
        self.0
            .ensure_network(name, true)
            .map_err(|error| error.to_string())
    }

    fn remove_network(&self, name: &str) {
        let _ = Docker::remove_network(&self.0, name);
    }

    fn targets(&self) -> Vec<String> {
        let mut targets = vec![
            selftest::PUBLIC.to_string(),
            selftest::PROXY_TARGET.to_string(),
            selftest::MCP_PROXY_TARGET.to_string(),
        ];
        if let Some(gateway) = self.0.gateway("bridge") {
            targets.push(format!("{gateway}:{}", selftest::HOST_PORT));
        }
        targets
    }

    fn probe(
        &self,
        network: &str,
        image: &str,
        targets: &[String],
    ) -> Result<selftest::Report, String> {
        let mut arguments = vec![
            "run".to_string(),
            "--rm".to_string(),
            "--network".to_string(),
            network.to_string(),
            image.to_string(),
            "node".to_string(),
            "-e".to_string(),
            selftest::PROBE.to_string(),
        ];
        arguments.extend(targets.iter().cloned());
        match self.0.attempt(&arguments, selftest::PROBE_TIMEOUT) {
            Ok(Some(report)) => Ok(selftest::Report {
                code: report.code,
                reached: report.reached,
                complaint: report.complaint,
            }),
            Ok(None) => Err(format!(
                "the probe did not finish within {} seconds and was killed",
                selftest::PROBE_TIMEOUT.as_secs()
            )),
            Err(error) => Err(error.to_string()),
        }
    }

    fn proxy(&self, name: &str) -> Option<String> {
        self.0.running(name).then(|| name.to_string())
    }

    fn join_proxy(&self, network: &str, name: &str) -> Result<(), String> {
        self.0
            .join_network(network, name, PROXY_ALIAS)
            .map_err(|error| error.to_string())
    }

    fn leave_proxy(&self, network: &str, name: &str) {
        let _ = Docker::leave_network(&self.0, network, name);
    }

    fn key_proxy(&self, name: &str) -> Option<String> {
        self.0.running(name).then(|| name.to_string())
    }

    fn join_key_proxy(&self, network: &str, name: &str) -> Result<(), String> {
        self.0
            .join_network(network, name, crate::key::KEY_PROXY_ALIAS)
            .map_err(|error| error.to_string())
    }

    fn leave_key_proxy(&self, network: &str, name: &str) {
        let _ = Docker::leave_network(&self.0, network, name);
    }
}

/// Every check's answer, in the order `doctor` prints them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub depth: Depth,
    pub findings: Vec<Finding>,
}

impl Report {
    /// Whether anything failed, which is exactly what the exit code says.
    pub fn failed(&self) -> bool {
        self.findings.iter().any(Finding::is_failure)
    }

    /// The failures, in order — the "one actionable line per failure" half of the acceptance, for a caller that
    /// wants the sentences without the passes.
    pub fn failures(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(|finding| finding.is_failure())
    }

    /// The whole report as the operator reads it: the depth, one line per check, and the tally.
    pub fn render(&self) -> String {
        let mut text = format!("doctor: {}\n", self.depth);
        for finding in &self.findings {
            // A `String` cannot fail to be written to, which is why this is not a `?`.
            let _ = writeln!(text, "{finding}");
        }
        let count = |outcome: Outcome| {
            self.findings
                .iter()
                .filter(|finding| finding.outcome == outcome)
                .count()
        };
        let _ = writeln!(
            text,
            "doctor: {} findings: {} pass, {} fail, {} unknown, {} info",
            self.findings.len(),
            count(Outcome::Pass),
            self.failures().count(),
            count(Outcome::Unknown),
            count(Outcome::Information)
        );
        text
    }
}

/// A catalogue problem as one report line: **info** in `--quick`, **fail** in `--full`.
///
/// `doctor --quick` reports the composed environment, so an optional runtime or device that is absent right now must
/// not refuse a run — the broker refuses the create that asks for it. The same line is a failure in `--full`, which
/// is the deeper reading and not a gate on starting (ADR-0193 D4).
pub(super) fn catalogue_problem(depth: Depth, check: Check, sentence: String) -> Finding {
    match depth {
        Depth::Quick => Finding::information(check, sentence),
        Depth::Full => Finding::fail(check, sentence),
    }
}

/// Run the checks `depth` names, in the order the report prints them.
///
/// The order is the operator's: Compose, the checks the controller refuses on (with V2's merge trial beside git),
/// disk, database, one finding per project, runtime and device catalogues, then the archive. `--full` appends the
/// container and credential questions, including the controller's health probe.
pub fn run(config: &Config, depth: Depth, tools: &Tools, machine: &dyn Machine) -> Report {
    let mut findings = vec![tools.host.compose()];
    let mut docker_ok = false;
    for finding in preflight::report_with(config, &tools.preflight) {
        match finding.check {
            Check::Docker => {
                docker_ok = finding.outcome == Outcome::Pass;
                findings.push(finding);
            }
            Check::Git => {
                let git_ok = finding.outcome == Outcome::Pass;
                findings.push(finding);
                findings.push(merge(&tools.preflight.git, git_ok));
            }
            _ => findings.push(finding),
        }
    }
    let because = "the docker check above failed";
    findings.push(database(config));
    findings.extend(project_images(config, machine, docker_ok, because));
    findings.extend(runtime::findings(
        config, machine, docker_ok, because, depth,
    ));
    findings.extend(device::findings(config, machine, depth));
    findings.extend(resources::findings(config));
    findings.extend(dictation(config, depth));
    findings.push(archive(config));
    if depth == Depth::Full {
        findings.push(openssl(&tools.preflight.openssl));
        let image = config.base_image.as_str();
        let isolation = selftest::Names::fixed();
        findings.push(network(machine, &isolation, image, docker_ok, because));
        let names = proxies::names();
        findings.push(proxy(machine, names[0], PROXY_ALIAS, docker_ok, because));
        findings.push(proxy(
            machine,
            names[1],
            KEY_PROXY_ALIAS,
            docker_ok,
            because,
        ));
        findings.push(proxy(
            machine,
            names[2],
            crate::mcpproxy::MCP_PROXY_ALIAS,
            docker_ok,
            because,
        ));
        findings.push(proxy(
            machine,
            names[3],
            crate::pinned::PINNED_PROXY_ALIAS,
            docker_ok,
            because,
        ));
        findings.push(image_check(machine, image, docker_ok, because));
        findings.push(controller(config));
        for tool in key::TOOLS {
            findings.push(tool_key(config, tool));
        }
        findings.push(linear(config));
    }
    Report { depth, findings }
}

/// Whether the deployed controller answers `/api/health` with a Holosmith payload.
fn controller(config: &Config) -> Finding {
    let listen = config.control_listen;
    match crate::http::health::ask(listen) {
        Ok(answer) => Finding::pass(
            Check::Controller,
            format!(
                "GET /api/health on {listen} answers Holosmith {}",
                answer.version
            ),
        ),
        Err(sentence) => Finding::fail(
            Check::Controller,
            format!("the controller at {listen} did not answer health: {sentence}"),
        ),
    }
}

/// The dictation model finding at both depths and, at `--full`, the service backend comparison.
///
/// Disabled prints nothing at all. Enabled reports the operator-provided model as `info`/`fail` at quick/full, and
/// `--full` also asks the controller's `GET /api/dictation` so a config whose `[dictation] gpu` needs an overlay the
/// running service was not built with is reported as a mismatch rather than a silent CPU fallback.
fn dictation(config: &Config, depth: Depth) -> Vec<Finding> {
    if !config.dictation.enabled {
        return Vec::new();
    }
    let mut findings = vec![dictation_model(config, depth)];
    if depth == Depth::Full {
        findings.push(dictation_backend(config));
    }
    findings
}

/// Whether `<data_root>/dictation/model.bin` is a readable regular file the operator installed.
fn dictation_model(config: &Config, depth: Depth) -> Finding {
    let path = config.dictation_model_path();
    let directory = path.parent().unwrap_or(&config.data_root);
    let problem = |reason: String| {
        catalogue_problem(
            depth,
            Check::Dictation,
            format!(
                "the dictation model at {} {reason}: install the Whisper model as a regular 0600 file in the 0700 \
                 directory {} owned by the data root owner, or set [dictation] enabled = false",
                path.display(),
                directory.display()
            ),
        )
    };
    match std::fs::metadata(&path) {
        Ok(metadata) if !metadata.is_file() => problem("is not a regular file".to_string()),
        Ok(metadata) => match std::fs::File::open(&path) {
            Ok(_) => Finding::pass(
                Check::Dictation,
                format!(
                    "the dictation model at {} is readable ({} bytes)",
                    path.display(),
                    metadata.len()
                ),
            ),
            Err(error) => problem(format!("is not readable ({error})")),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            problem("is missing".to_string())
        }
        Err(error) => problem(format!("could not be read ({error})")),
    }
}

/// How long the doctor waits for `GET /api/dictation`: one loopback request to the machine's controller.
const DICTATION_ASK_TIMEOUT: Duration = Duration::from_secs(3);
/// The largest dictation status body the doctor reads before treating the answer as malformed.
const MAX_DICTATION_ANSWER: usize = 8 * 1024;

/// Whether the running dictation service's backend matches `[dictation] gpu` and whether it is available.
fn dictation_backend(config: &Config) -> Finding {
    let gpu = config.dictation.gpu;
    let expected = DictationBackend::from_gpu(gpu);
    match ask_dictation_status(config.control_listen) {
        Ok(status) => {
            if status.backend != expected {
                let (overlay, target) = match expected {
                    DictationBackend::Cpu => ("compose.yaml", "dictation"),
                    DictationBackend::Vulkan => ("compose.vulkan.yaml", "dictation-vulkan"),
                    DictationBackend::Rocm => ("compose.rocm.yaml", "dictation-rocm"),
                };
                let compose_files = if expected == DictationBackend::Cpu {
                    overlay.to_string()
                } else {
                    format!("compose.yaml and {overlay}")
                };
                let expected_rebuild = dictation_rebuild_command(expected);
                let observed_gpu = dictation_gpu_word(status.backend);
                let observed_rebuild = dictation_rebuild_command(status.backend);
                Finding::fail(
                    Check::Dictation,
                    format!(
                        "[dictation] gpu = \"{}\" requires {compose_files} to build the {target} target, but the \
                         dictation service reports backend {}: rebuild and start the dictation service with \
                         `{expected_rebuild}`, or change [dictation] gpu to \"{observed_gpu}\" to match the running \
                         service and rebuild with `{observed_rebuild}`, then `docker compose restart dictation`",
                        gpu.as_str(),
                        status.backend.as_str()
                    ),
                )
            } else if !status.available {
                Finding::fail(
                    Check::Dictation,
                    format!(
                        "the dictation service reports backend {} but available: false, so [dictation] gpu = \"{}\" \
                         is configured with a service or model that cannot start: check `docker compose logs \
                         dictation` and that the model at {} is installed and readable, then `docker compose restart \
                         dictation`",
                        status.backend.as_str(),
                        gpu.as_str(),
                        config.dictation_model_path().display()
                    ),
                )
            } else {
                Finding::pass(
                    Check::Dictation,
                    format!(
                        "the dictation service reports available backend {}, matching [dictation] gpu = \"{}\"",
                        status.backend.as_str(),
                        gpu.as_str()
                    ),
                )
            }
        }
        Err(reason) => Finding::unknown(
            Check::Dictation,
            format!(
                "whether the dictation service's backend matches [dictation] gpu = \"{}\" was not measured ({reason}): \
                 this is not a verdict about the machine",
                gpu.as_str()
            ),
        ),
    }
}

/// The `[dictation] gpu` word that selects a backend, so a mismatch names a valid config value.
fn dictation_gpu_word(backend: DictationBackend) -> &'static str {
    match backend {
        DictationBackend::Cpu => "off",
        DictationBackend::Vulkan => "vulkan",
        DictationBackend::Rocm => "rocm",
    }
}

/// The `docker compose` rebuild command that produces a backend's target and overlay.
fn dictation_rebuild_command(backend: DictationBackend) -> String {
    match backend {
        DictationBackend::Cpu => "docker compose up -d --build dictation".to_string(),
        DictationBackend::Vulkan => {
            "docker compose -f compose.yaml -f compose.vulkan.yaml up -d --build dictation"
                .to_string()
        }
        DictationBackend::Rocm => {
            "docker compose -f compose.yaml -f compose.rocm.yaml up -d --build dictation"
                .to_string()
        }
    }
}

/// Ask the controller for `GET /api/dictation` over loopback, one request per connection.
fn ask_dictation_status(listen: SocketAddr) -> Result<DictationStatus, String> {
    if listen.port() == 0 {
        return Err(format!(
            "{listen} asks the kernel for a port, so there is no address to ask for the dictation status"
        ));
    }
    let host = if listen.ip().is_unspecified() {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        listen.ip()
    };
    let target = SocketAddr::new(host, listen.port());
    let mut stream = TcpStream::connect_timeout(&target, DICTATION_ASK_TIMEOUT)
        .map_err(|error| format!("GET /api/dictation on {target} could not be asked ({error})"))?;
    let _ = stream.set_read_timeout(Some(DICTATION_ASK_TIMEOUT));
    let _ = stream.set_write_timeout(Some(DICTATION_ASK_TIMEOUT));
    stream
        .write_all(b"GET /api/dictation HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .map_err(|error| format!("GET /api/dictation on {target} could not be sent ({error})"))?;
    let mut answer = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                answer.extend_from_slice(&buffer[..read]);
                if answer.len() >= MAX_DICTATION_ANSWER {
                    break;
                }
            }
            Err(error) => {
                return Err(format!(
                    "GET /api/dictation on {target} was not answered ({error})"
                ));
            }
        }
    }
    let text = String::from_utf8_lossy(&answer);
    let (head, body) = text.split_once("\r\n\r\n").ok_or_else(|| {
        format!("GET /api/dictation on {target} answered no complete header block")
    })?;
    let status = head.lines().next().unwrap_or_default();
    if !status.contains(" 200") {
        return Err(format!(
            "GET /api/dictation on {target} answered {status:?} rather than 200"
        ));
    }
    serde_json::from_str::<DictationStatus>(body).map_err(|error| {
        format!(
            "GET /api/dictation on {target} answered a body that is not the dictation status ({error})"
        )
    })
}

/// How much disk the sessions' record holds, named once so a corpus nothing else reads is not invisible disk.
///
/// A `Pass` in both depths: the archive is not a requirement (the controller never reads it), and a project with none is a
/// machine where nothing has been deleted yet. One line for the whole archive rather than one per project, because
/// the number an operator acts on is the total.
fn archive(config: &Config) -> Finding {
    let root = crate::archive::root(&config.data_root);
    let sizes = crate::archive::sizes(&config.data_root);
    if sizes.is_empty() {
        return Finding::pass(
            Check::Archive,
            format!(
                "there is no archived session record at {} yet; a delete keeps one session.log and pi's transcript \
                 per session, ten per project",
                root.display()
            ),
        );
    }
    let total: u64 = sizes.iter().map(|(_, bytes)| *bytes).sum();
    let projects: Vec<String> = sizes
        .iter()
        .map(|(project, bytes)| format!("{project} {}", bytes_amount(*bytes)))
        .collect();
    Finding::pass(
        Check::Archive,
        format!(
            "{} holds {} in {} ({}); the ten most recent sessions of each project are kept and the rest pruned",
            root.display(),
            bytes_amount(total),
            if projects.len() == 1 {
                "one project".to_string()
            } else {
                format!("{} projects", projects.len())
            },
            projects.join(", ")
        ),
    )
}

/// A byte count as a person reads it: whole units, one decimal at most, because a `doctor` line is a sentence.
fn bytes_amount(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    const GIB: u64 = MIB * 1024;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{} KiB", bytes / KIB)
    } else {
        format!("{bytes} bytes")
    }
}

/// Whether `openssl` runs, which `holosmith proxy key` needs: the artifact is static and has no TLS stack, so the
/// one command that reads a provider's certificate is a child process (ADR-0048, ADR-0071).
///
/// **`--full` only**, and that is a decision rather than an ordering accident: `doctor --quick` reports the composed environment,
/// so a check there is a refusal. A machine with no `openssl` still serves: the key
/// proxy answers `502` for the one route that needs a certificate, and nothing else on a request path asks for one.
/// `--full` is where "is everything an operator will expect actually there" belongs.
///
/// A `Pass` with the version line, because the version is what tells an operator which `openssl` their `PATH`
/// resolves: `s_client`'s behaviour depends on it, and the machine's own answer is the only honest evidence.
fn openssl(program: &Path) -> Finding {
    let output = match Command::new(program).arg("version").output() {
        Ok(output) => output,
        Err(error) => {
            return Finding::fail(
                Check::Openssl,
                format!(
                    "`{} version` is not runnable ({error}): `holosmith proxy key` reads a provider's \
                     certificate through `openssl`, so that command will answer 502 until it is installed",
                    program.display()
                ),
            );
        }
    };
    let said = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() {
        let refused = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let refused = if refused.is_empty() { said } else { refused };
        return Finding::fail(
            Check::Openssl,
            format!(
                "`{} version` answered a failure ({refused}): `holosmith proxy key` needs it, so that command \
                 will answer 502 until it runs",
                program.display()
            ),
        );
    }
    Finding::pass(
        Check::Openssl,
        if said.is_empty() {
            format!("`{} version` runs", program.display())
        } else {
            said
        },
    )
}

/// Whether the key this machine stores for one tool still answers, asked of the tool's own host.
///
/// A tool key is rotated with `printf '%s' <key> | holosmith key set <tool>`, and nothing else on this machine shows
/// whether the new value works: the MCP proxy reads the store per request, so the next session call would be the
/// first evidence, and a revoked key would arrive as a tool call's 401 long after the rotation looked successful.
/// This is the one measurement that closes that gap (ADR-0101).
///
/// A key the host accepts is only half of what an operator wants to know: the mode `[linear] mcp` decides whether any
/// session's agent is configured with the server that spends it, so the pass sentence of the row that mode is about
/// names it and what it means for a session (ADR-0102, [`linear_mode`]).
///
/// **`--full` only.** `--quick` reports the composed environment, so a check there refuses a start, and a
/// machine whose stored key is refused runs sessions that never call a tool — the key is not a machine requirement,
/// and it is nobody's boot to refuse.
fn tool_key(config: &Config, tool: &Tool) -> Finding {
    let store = Store::from_data_root(&config.data_root);
    let stored = store
        .load()
        .map(|secrets| Store::tool_key(&secrets, tool.id).map(str::to_string))
        .map_err(|error| error.to_string());
    tool_key_from(&store, tool, linear_mode(config, tool), stored, |key| {
        // `doctor` is synchronous and is never called from inside a runtime, so a runtime of its own is the smallest
        // way to spend the one TLS client the proxies use. A runtime that cannot be built is "not measured" — there
        // is no fact about the key in a machine that could not start one (ADR-0101).
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(mcpproxy::probe(tool, key)),
            Err(error) => Probe::Unmeasured(format!(
                "an async runtime for the TLS client could not be built ({error})"
            )),
        }
    })
}

/// The machine's mode, for the one row it is a setting about.
///
/// `[linear] mcp` decides whether a session's agent is configured with the Linear server, so it is a fact about Linear
/// and not about a tool key in general: the pass arm prints the key `[linear] mcp` and its word, which would be a false
/// sentence about a second row's key. So the row is named here rather than the tool table assumed to have one entry, and
/// every other row answers `None` and gets the pass sentence that claims no mode (ADR-0102 D1: a future row inherits
/// the rule, not the sentence).
fn linear_mode(config: &Config, tool: &Tool) -> Option<LinearMcp> {
    (tool.id == "linear").then_some(config.linear.mcp)
}

/// The arms of [`tool_key`], as one function of the store's read, the row's mode and the probe's answer.
///
/// | state | outcome |
/// | --- | --- |
/// | the store cannot be read | **fail**, naming the path, the error and the command that rewrites it |
/// | no key is stored for this row | **unknown**, in the MCP proxy's own 503 sentence |
/// | the key answers 2xx | **pass**, naming the status, the endpoint and the host — and, on a row with a mode, `[linear] mcp` and what it makes of the key for a session |
/// | it answers 401 or 403 | **fail** — the key is wrong or revoked, and a new one is the fix |
/// | any other status | **unknown** — not a verdict about the key |
/// | no status at all | **unknown**, naming what stopped the measurement |
///
/// `mode` is `[linear] mcp` for the row it is about and `None` for every other row (see [`linear_mode`]), because the
/// key decides whether a session's agent is configured with a Linear server at all (ADR-0100). A key the host accepts
/// is a fact about the key; whether a session spends it is a second fact, and a sentence that carried only the first
/// was measured claiming a session's next tool call while the machine's mode was `off` and no session had a Linear
/// server. So the pass arm names both where the row has a mode, and only what a tool call spends where it does not.
///
/// The probe is a closure rather than a value because it is only spent when a key is stored: a machine with no key is
/// one line and no request. `stored` carries the store's own `Err` so the first arm is the readable sentence a
/// missing permission needs.
fn tool_key_from(
    store: &Store,
    tool: &Tool,
    mode: Option<LinearMcp>,
    stored: Result<Option<String>, String>,
    probe: impl FnOnce(&str) -> Probe,
) -> Finding {
    let key = match stored {
        Err(error) => {
            return Finding::fail(
                Check::ToolKey,
                format!(
                    "the key store at {} could not be read ({error}): a {} key it holds cannot be spent, and \
                     `holosmith key set {}` writes a store this machine can read again",
                    store.path().display(),
                    tool.id,
                    tool.id
                ),
            );
        }
        Ok(None) => {
            return Finding::unknown(Check::ToolKey, mcpproxy::no_key_sentence(tool.id));
        }
        Ok(Some(key)) => key,
    };
    match probe(&key) {
        Probe::Status { status, endpoint } => {
            let target = format!("POST {endpoint} on {}", tool.host);
            match status {
                200..=299 => Finding::pass(
                    Check::ToolKey,
                    match mode {
                        None => format!(
                            "the stored {} key answered {status} for {target}, so the next tool call of a session \
                             that may reach the proxy spends one this host accepts",
                            tool.id
                        ),
                        Some(mode @ LinearMcp::Off) => format!(
                            "the stored {} key answered {status} for {target}, but [linear] mcp is {}, so this \
                             machine configures no session with it: readonly or write is what configures a session",
                            tool.id,
                            mode.as_str()
                        ),
                        Some(mode @ (LinearMcp::ReadOnly | LinearMcp::Write)) => format!(
                            "the stored {} key answered {status} for {target}, and [linear] mcp is {}, so the next \
                             tool call of a session that may reach the proxy spends one this host accepts",
                            tool.id,
                            mode.as_str()
                        ),
                    },
                ),
                401 | 403 => Finding::fail(
                    Check::ToolKey,
                    format!(
                        "the stored {} key is refused: {target} answered {status}, so the key is wrong or has been \
                         revoked — issue a new one and store it with `holosmith key set {}`",
                        tool.id, tool.id
                    ),
                ),
                _ => Finding::unknown(
                    Check::ToolKey,
                    format!(
                        "{target} answered {status}, which says nothing about whether the stored {} key is accepted: \
                         this is not a verdict about the key",
                        tool.id
                    ),
                ),
            }
        }
        Probe::Unmeasured(said) => Finding::unknown(
            Check::ToolKey,
            format!(
                "whether the stored {} key still answers was not measured ({said}): this is not a verdict about the \
                 key",
                tool.id
            ),
        ),
    }
}

/// Whether this machine's Linear configuration has anything to spend.
///
/// A different question from [`tool_key`]'s, which asks whether the stored credential still answers. This one asks
/// whether the machine is configured to make a session call Linear at all: `[linear] mcp` decides whether a session's
/// agent is given the server (`mcpproxy::client_config`, and the same word `BrokerBackend` joins the proxy by), so a
/// mode that is not `off` with no key stored is a machine every Linear tool call of every session answers `503` on —
/// while the session itself goes on unharmed after the failed call, which is why nothing else on the machine refuses
/// over it (ADR-0100, ADR-0157).
///
/// **A pure function of the config and the store.** No daemon, no `openssl`, no network, no runtime: the key's
/// validity is [`tool_key`]'s measurement, and repeating it here would be two probes of one key and two sentences that
/// could disagree. What this line adds is the half `tool-key` cannot see — a machine configured to do something it has
/// no credential to do.
///
/// **`--full` only**, for [`tool_key`]'s reason: `--quick` reports the composed environment, and a configured mode with no key
/// still serves, so it is nobody's boot to refuse.
///
/// The arms are in [`linear_finding`]'s table, which is also where the store's read is turned into a sentence.
fn linear(config: &Config) -> Finding {
    let mode = config.linear.mcp;
    let store = Store::from_data_root(&config.data_root);
    let stored = store
        .load()
        .map(|secrets| Store::tool_key(&secrets, "linear").map(str::to_string))
        .map_err(|error| error.to_string());
    linear_finding(mode, &store, stored)
}

/// The arms of [`linear`], as one function of the mode, the store's path and the store's read.
///
/// | state | outcome |
/// | --- | --- |
/// | `[linear] mcp` is `off` | **unknown** — nothing is configured, so there is no verdict; `readonly` or `write` is what configures one |
/// | configured, no key stored | **fail** — the mode, the endpoint every session is pointed at, the proxy's own 503, and that the session itself survives the call |
/// | configured, key stored | **pass** — the mode and the endpoint, deferring the key's validity to `tool-key` |
/// | the store cannot be read | **unknown** — naming the path and deferring to that same `fail`; one cause, one failure |
/// | the tool table has no row for a configured mode | **fail** — the sentence a session's start would fail with |
///
/// The missing-key arm is a **failure** and not an unknown, which is the one arm worth arguing: an unknown is for a
/// check that did not produce a verdict, and nothing here is unmeasured — the mode is a value in the config, the key's
/// absence is a value in the store, and a machine told to configure a session with Linear and given nothing to spend is
/// a machine doing something it cannot do.
fn linear_finding(
    mode: LinearMcp,
    store: &Store,
    stored: Result<Option<String>, String>,
) -> Finding {
    if !mode.configures() {
        return Finding::unknown(
            Check::Linear,
            format!(
                "[linear] mcp is {}, so this machine configures no session with Linear and has no key to spend: \
                 readonly or write is what configures one",
                mode.as_str()
            ),
        );
    }
    // A mode the tool table cannot answer is a defect of this build rather than of the machine, and it is still a
    // failure: the sentence is the one a session's start fails with, so the two readings of one row agree.
    let url = match mcpproxy::url(mode) {
        Ok(url) => url,
        Err(said) => return Finding::fail(Check::Linear, said),
    };
    match stored {
        Err(error) => Finding::unknown(
            Check::Linear,
            format!(
                "whether this machine's Linear {} configuration has a key to spend was not measured (the key store \
                 at {} could not be read ({error})): `tool-key` is where that failure is reported, and one cause is \
                 one failure",
                mode.as_str(),
                store.path().display()
            ),
        ),
        Ok(None) => Finding::fail(
            Check::Linear,
            format!(
                "[linear] mcp is {}, so every session's agent is pointed at {url}, and no linear key is stored: \
                 every call there answers 503 ({}). The session is not marked error and goes on after the failed tool \
                 call, and a session with Internet access off reaches this proxy too, so a Linear tool is a tool it \
                 has and cannot use until `holosmith key set linear` stores one",
                mode.as_str(),
                mcpproxy::no_key_sentence("linear")
            ),
        ),
        Ok(Some(_)) => Finding::pass(
            Check::Linear,
            format!(
                "[linear] mcp is {}, so every session's agent is pointed at {url}, and a linear key is stored for \
                 the proxy to spend: whether that key still answers is `tool-key`'s line and not this one's",
                mode.as_str()
            ),
        ),
    }
}

/// The database's schema against this binary's, read without writing it (ADR-0202).
///
/// The controller creates the schema for a missing or empty database and refuses any other recorded version;
/// `doctor` refuses with the same sentence. A machine that has never served has no file and that is a pass — a first
/// boot is not a problem to fix.
fn database(config: &Config) -> Finding {
    let path = config.data_root.join(db::DATABASE_FILE);
    match db::schema_state(&path) {
        Ok(db::SchemaState::Absent) => Finding::pass(
            Check::Database,
            format!(
                "there is no database at {} yet: the controller creates the schema on first start",
                path.display()
            ),
        ),
        Ok(db::SchemaState::Empty) => Finding::pass(
            Check::Database,
            format!(
                "the database at {} is empty: the controller creates the schema on first start",
                path.display()
            ),
        ),
        Ok(db::SchemaState::Current) => Finding::pass(
            Check::Database,
            format!(
                "the database at {} is at schema {}",
                path.display(),
                schema::SCHEMA_VERSION
            ),
        ),
        Ok(db::SchemaState::Mismatch(recorded)) => {
            Finding::fail(Check::Database, schema::mismatch_sentence(&path, recorded))
        }
        Err(error) => Finding::fail(
            Check::Database,
            format!(
                "the database at {} could not be read ({error}): check that this user can read the data \
                 root, because the controller cannot open it either",
                path.display()
            ),
        ),
    }
}

/// V2: `git merge-tree --write-tree` answers 0 for a clean merge and 1 with the path for a conflict.
///
/// The trial is a real repository — one commit, two branches that diverge on one file, and a third commit on the
/// other side that does not — because the only honest answer to "does this git do it" is to ask it. It lives in
/// `std::env::temp_dir()` and is removed whatever happened: `doctor` leaves no state behind (ADR-0054).
///
/// **The scratch directory is one call's own, and the name says so.** A name made of a constant and the process id is
/// a directory every caller in this process shares, and `merge` *removes it before and after* the trial — so two calls
/// at once (the gate's test threads run `doctor`'s whole list more than once in parallel) each delete the tree the
/// other is filling. It is the same defect `rollback`'s test helper records for its own scratch tree, and the answer is
/// the same one: a counter, so no two calls can name one path. [`merge_at`] is what a caller that wants to name the
/// path itself calls, which is how the "could not run" arm is measured without a machwide path to break.
///
/// **The trial-merge fallback is not implemented**, and this is the decision ADR-0054 records rather than a gap:
/// the git check refuses anything older than [`preflight::MIN_GIT`], which is the release `--write-tree` arrived
/// in, so a git that lacks it never reaches this function at all — [`merge`]'s `git_ok` arm is `unknown`, and the
/// machine has already failed on `git`. The spec's "if the git version lacks it" therefore cannot happen on a
/// machine `doctor` would pass, which is the same shape as ADR-0035's unneeded V1 fallback.
fn merge(git: &Path, git_ok: bool) -> Finding {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let scratch =
        std::env::temp_dir().join(format!("holosmith-doctor-{}-{seq}", std::process::id()));
    merge_at(git, git_ok, &scratch)
}

/// [`merge`]'s body, with the scratch directory the caller names.
///
/// The path is a parameter so that the one thing this check needs from the filesystem is the caller's: production
/// passes the name [`merge`] made for this call, and the test that measures the "cannot run" arm passes a path only
/// it uses — a file where a directory has to be made — instead of blocking the path every other caller shares.
fn merge_at(git: &Path, git_ok: bool, scratch: &Path) -> Finding {
    if !git_ok {
        return Finding::unknown(
            Check::Merge,
            format!(
                "not measured: the git check above failed, so this git's `merge-tree --write-tree` was not tried \
                 — it is the {}.{} release that arrived in, and the trial-merge fallback is not implemented \
                 because a git older than that cannot run item 12's mergeability check at all (ADR-0054)",
                preflight::MIN_GIT.0,
                preflight::MIN_GIT.1
            ),
        );
    }
    let _ = std::fs::remove_dir_all(scratch);
    let trial = trial(git, scratch);
    let _ = std::fs::remove_dir_all(scratch);
    match trial {
        Ok(None) => Finding::pass(
            Check::Merge,
            "`git merge-tree --write-tree` answered 0 for a clean merge and 1 with the path for a conflict",
        ),
        Ok(Some(said)) => Finding::fail(
            Check::Merge,
            format!(
                "`git merge-tree --write-tree` does not behave as item 12 needs: {said} — upgrade git, or install a \
                 build that has merge-tree"
            ),
        ),
        Err(said) => Finding::unknown(
            Check::Merge,
            format!(
                "the merge trial could not run in {} ({said}): this is not a verdict about mergeability, and \
                 `git` needs a writable temporary directory",
                scratch.display()
            ),
        ),
    }
}

/// The two measurements, as `Ok(None)` when they behave, `Ok(Some(sentence))` when they answered something else,
/// and `Err(sentence)` when the trial could not run at all.
fn trial(git: &Path, dir: &Path) -> Result<Option<String>, String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    // `init -b` needs 2.28, which the version check above has already established.
    git_ok(
        git,
        dir,
        &with_identity(&["init", "--quiet", "-b", "main", "."]),
    )?;
    write(dir, MERGE_FILE, "base\n")?;
    git_ok(git, dir, &with_identity(&["add", MERGE_FILE]))?;
    git_ok(
        git,
        dir,
        &with_identity(&["commit", "--quiet", "-m", "base"]),
    )?;
    // Two branches that change the same line, which is the conflict; and a commit on `main` that changes nothing
    // the other branch touched, which is the clean merge.
    git_ok(
        git,
        dir,
        &with_identity(&["checkout", "--quiet", "-b", "left"]),
    )?;
    write(dir, MERGE_FILE, "left\n")?;
    git_ok(
        git,
        dir,
        &with_identity(&["commit", "--quiet", "-a", "-m", "left"]),
    )?;
    git_ok(git, dir, &with_identity(&["checkout", "--quiet", "main"]))?;
    git_ok(
        git,
        dir,
        &with_identity(&["checkout", "--quiet", "-b", "right"]),
    )?;
    write(dir, MERGE_FILE, "right\n")?;
    git_ok(
        git,
        dir,
        &with_identity(&["commit", "--quiet", "-a", "-m", "right"]),
    )?;
    git_ok(git, dir, &with_identity(&["checkout", "--quiet", "main"]))?;
    write(dir, MERGE_ADDED, "added\n")?;
    git_ok(git, dir, &with_identity(&["add", MERGE_ADDED]))?;
    git_ok(
        git,
        dir,
        &with_identity(&["commit", "--quiet", "-m", "added"]),
    )?;

    let clean = git_output(
        git,
        dir,
        &with_identity(&["merge-tree", "--write-tree", "main", "left"]),
    )?;
    let conflict = git_output(
        git,
        dir,
        &with_identity(&["merge-tree", "--write-tree", "left", "right"]),
    )?;
    let clean_code = clean.status.code().unwrap_or(-1);
    let conflict_code = conflict.status.code().unwrap_or(-1);
    let clean_out = String::from_utf8_lossy(&clean.stdout);
    let conflict_out = String::from_utf8_lossy(&conflict.stdout);
    if clean_code != 0 {
        return Ok(Some(format!(
            "a merge that does not conflict answered {clean_code} ({})",
            tail(&clean_out)
        )));
    }
    if clean_out.trim().lines().count() != 1 {
        return Ok(Some(format!(
            "a clean merge printed {} lines where the tree's id is one: {}",
            clean_out.trim().lines().count(),
            tail(&clean_out)
        )));
    }
    if conflict_code != 1 || !conflict_out.contains(MERGE_FILE) {
        return Ok(Some(format!(
            "a conflict answered {conflict_code} with {:?} where 1 and the path {MERGE_FILE} were expected",
            tail(&conflict_out)
        )));
    }
    Ok(None)
}

/// The trial's git flags: an identity (a machine may have none configured), no hooks (a global `core.hooksPath` is
/// somebody else's code, and the trial commits) and no signing (a machine that signs every commit by default would
/// otherwise turn "this git can merge" into "this machine has a GPG agent running").
const IDENTITY: [&str; 10] = [
    "-c",
    "user.name=holosmith",
    "-c",
    "user.email=doctor@holosmith.invalid",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "tag.gpgsign=false",
];

/// [`IDENTITY`] followed by one git command.
fn with_identity<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    let mut all: Vec<&'a str> = IDENTITY.to_vec();
    all.extend_from_slice(rest);
    all
}

/// One `git` invocation inside the trial: `git -C <dir> <arguments>`.
fn git_output(git: &Path, dir: &Path, arguments: &[&str]) -> Result<std::process::Output, String> {
    Command::new(git)
        .arg("-C")
        .arg(dir)
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| format!("`git {}` could not be run: {error}", arguments.join(" ")))
}

/// The same, insisting on a zero exit and naming git's own answer when it is not.
fn git_ok(git: &Path, dir: &Path, arguments: &[&str]) -> Result<(), String> {
    let output = git_output(git, dir, arguments)?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "`git {}` answered {} ({})",
        arguments.join(" "),
        output.status.code().unwrap_or(-1),
        tail(&String::from_utf8_lossy(&output.stderr))
    ))
}

/// A few words of a git answer, for a sentence: one line, bounded.
fn tail(text: &str) -> String {
    let said = text.trim();
    let first = said.lines().next().unwrap_or_default();
    if first.chars().count() > 200 {
        first.chars().take(200).collect()
    } else {
        first.to_string()
    }
}

/// A file the trial needs.
fn write(dir: &Path, name: &str, body: &str) -> Result<(), String> {
    std::fs::write(dir.join(name), body)
        .map_err(|error| format!("{name} could not be written: {error}"))
}

/// The machine's network isolation, measured by the self-test (ADR-0044) — whose **bare probe is the
/// network-off probe**: a container on a temporary internal network that reaches neither the internet, nor the
/// host, nor the egress proxy's alias. The proxy-joined pass is [`selftest::pair`], a `debug`/`warn` line rather
/// than a verdict, which is why one outcome speaks for both halves here.
fn network(
    machine: &dyn Machine,
    names: &selftest::Names,
    image: &str,
    docker_ok: bool,
    because: &str,
) -> Finding {
    if !docker_ok {
        return Finding::unknown(
            Check::Network,
            not_measured(
                "the isolation and the network-off probe need a container",
                because,
            ),
        );
    }
    match machine.selftest(names, image) {
        selftest::Outcome::Passed => Finding::pass(
            Check::Network,
            "a probe container on a temporary internal network reached none of the ways out, and the network it \
             used was removed",
        ),
        selftest::Outcome::Failed(sentence) => Finding::fail(Check::Network, sentence),
        selftest::Outcome::Unknown(sentence) => Finding::unknown(Check::Network, sentence),
    }
}

/// Whether one of the machine's fixed proxy services is up. Read, never started: Compose owns them
/// (ADR-0045/0048).
fn proxy(
    machine: &dyn Machine,
    name: &str,
    alias: &str,
    docker_ok: bool,
    because: &str,
) -> Finding {
    if !docker_ok {
        return Finding::unknown(
            Check::Proxy,
            not_measured(
                &format!("whether {name} is running needs the daemon"),
                because,
            ),
        );
    }
    if machine.running(name) {
        return Finding::pass(
            Check::Proxy,
            format!("{name} is running on the `egress` network, resolved by sessions as `{alias}`"),
        );
    }
    Finding::fail(
        Check::Proxy,
        format!(
            "{name} is not running: it is one of the Compose stack's proxy services, so start the stack or that \
             service and check its logs"
        ),
    )
}

/// Whether the configured session image — the one `base_image` names — runs the pi this binary is built for **and
/// carries this binary's labels** (spec's build-and-release note: "`doctor` fails if the agent image's pi differs
/// from it").
///
/// The pi question is the same two functions asserts with at a launch — [`agent::version_of`] and
/// [`agent::version_check`] — asked on demand, so the sentence an operator reads here is the one a session would
/// fail with. The labels are the second half the pi version cannot answer: an image can run the pinned pi and
/// still carry a git tag or a digest that this binary did not build, which is why `doctor` compares the same four
/// keys (ADR-0057).
///
/// An image with **no** Holosmith labels at all is a pass, on the pi sentence plus a remark saying what could not
/// be compared: `pi-agent:local` is a supported way to run a session, and a doctor that failed on it would
/// refuse a machine the spec allows.
fn image_check(machine: &dyn Machine, image: &str, docker_ok: bool, because: &str) -> Finding {
    if !docker_ok {
        return Finding::unknown(
            Check::Image,
            not_measured(
                "asking the image for its pi version needs the daemon",
                because,
            ),
        );
    }
    let found = match machine.image_pi(image) {
        Ok(found) => found,
        Err(said) => {
            return Finding::fail(
                Check::Image,
                format!(
                    "the session image {image} did not run ({said}): build it with `holosmith image build \
                     --base --force`, or point `base_image` at an image that has pi"
                ),
            );
        }
    };
    let found = match agent::version_check(image, &found) {
        Ok(found) => found,
        Err(sentence) => return Finding::fail(Check::Image, sentence),
    };
    // The expected labels include a digest of *this* binary, which is the bytes a build run from here would copy:
    // a doctor that compared the label set without one could not tell an image built from last week's artifact from
    // one built from this one (ADR-0057).
    let expected = match crate::images::own_digest() {
        Ok(digest) => Expectation::of_digest(Kind::Base, &digest),
        Err(sentence) => return Finding::fail(Check::Image, sentence),
    };
    match machine.image_labels(image) {
        // The image answered a run and then was not there: the daemon is answering two questions about the same
        // image inconsistently, which is a machine problem rather than an image's verdict — and it must not read
        // as "unlabelled", which is a pass, or as "no mismatch", which would hide it.
        Ok(None) => Finding::fail(
            Check::Image,
            format!(
                "the session image {image} ran `pi --version` and then was not there when its labels were read: the \
                 daemon is answering two questions about the same image inconsistently"
            ),
        ),
        // No Holosmith label at all is the by-hand image, and a pass: `pi-agent:local` is a supported way to run a
        // session (a machine that tagged its own image), and failing it would refuse a machine the spec allows.
        // The sentence says what it could not compare, so the pass is not read as a label comparison that agreed.
        Ok(Some(labels)) if expected.unbuilt(&labels) => Finding::pass(
            Check::Image,
            format!(
                "the session image {image} runs pi {found}, which is the pinned one, and it carries no Holosmith \
                 labels: it was not built from this binary's Dockerfile, so there is nothing to compare"
            ),
        ),
        Ok(Some(labels)) => {
            let mismatches = expected.mismatches(&labels);
            if mismatches.is_empty() {
                return Finding::pass(
                    Check::Image,
                    format!(
                        "the session image {image} runs pi {found} and carries this binary's labels (version {}, \
                         git tag {}, pi {}, binary sha256 {}…)",
                        expected.version,
                        expected.git_tag,
                        expected.pi_version,
                        &expected.binary[..12],
                    ),
                );
            }
            Finding::fail(
                Check::Image,
                format!(
                    "the session image {image} is not this binary's build: {} — `holosmith image build \
                     --base --force` rebuilds it, or point `base_image` at another image",
                    mismatches.join("; ")
                ),
            )
        }
        // An image that answers a run and not an inspect is a machine problem rather than an image's verdict, and
        // it still has to cost a line: a label read that failed silently would make a mismatched image a pass.
        Err(said) => Finding::fail(
            Check::Image,
            format!(
                "the session image {image} runs pi {found}, but its labels could not be read ({said}): building it \
                 with `holosmith image build --base --force` is the fix a label read that failed points at"
            ),
        ),
    }
}

/// The sentence a container-dependent check answers with when it was not asked, and why.
fn not_measured(what: &str, because: &str) -> String {
    format!("{what}, and {because}: this is not a verdict about the machine")
}

/// One finding per project under the projects root: which image its sessions run, and whether that image is built.
///
/// **`--quick`'s**, in both depths, because a project's image is what the next create is about to run and `--quick`
/// is the list the controller refuses on. Nothing here can be a failure: a project with no
/// recipe runs the base image, which is supported, and a project whose recipe has not been built yet will be built
/// on its first session. The arms are [`project_image`]'s.
///
/// A projects root that does not exist has no projects, which is an empty list and not a failure — the first
/// `project add` makes the directory, and `commands::project`'s list reads it the same way. A directory whose name is
/// not one a create would take is not a project ([`crate::projects::name_is_valid`]), which is what keeps
/// `.worktrees` — the build's own directory inside the projects root — out of the report.
pub(super) fn project_entries(config: &Config) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(&config.projects_root) else {
        return Vec::new();
    };
    let mut projects: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            // A project name is what the form takes, so a directory that is not one is not a project — and a name
            // that is not UTF-8 cannot be reported by name either.
            if !crate::projects::name_is_valid(&name) {
                return None;
            }
            Some((name, entry.path()))
        })
        .collect();
    // Sorted by name, so one machine's report is one report: a directory listing's order is the filesystem's.
    projects.sort();
    projects
}

fn project_images(
    config: &Config,
    machine: &dyn Machine,
    docker_ok: bool,
    because: &str,
) -> Vec<Finding> {
    project_entries(config)
        .into_iter()
        .map(|(project, root)| {
            project_image(
                &project,
                &root,
                &config.base_image,
                machine,
                docker_ok,
                because,
            )
        })
        .collect()
}

/// The finding for one project: the base image when it has no recipe, and its own tag when it has one.
///
/// | state | outcome |
/// | --- | --- |
/// | nothing at the path its own file names | **info** — its sessions run the base image, which has no compiler |
/// | a recipe that cannot become an image | **info**, in the recipe's own sentence naming the path — the create refuses, this line does not |
/// | a `holosmith.toml` this build will not take | **info**, in the file's own sentence with its position |
/// | a recipe, and the daemon did not answer | **unknown**, in the `because` voice the other container questions use |
/// | a recipe, and its image is there | **pass**, with the tag |
/// | a recipe, and its image is not there | **info** — it will be built on the first session |
fn project_image(
    project: &str,
    root: &Path,
    base_image: &str,
    machine: &dyn Machine,
    docker_ok: bool,
    because: &str,
) -> Finding {
    let resolved = match crate::projectimage::resolve(root, project, base_image) {
        Ok(resolved) => resolved,
        // A recipe the create would refuse is a fact worth printing and not a failure: a machine whose project
        // needs an edit still starts the controller, and the create is where the refusal belongs.
        Err(problem) => return Finding::information(Check::Project, problem.sentence()),
    };
    let Some(build) = resolved.build else {
        return Finding::information(
            Check::Project,
            format!(
                "{project} has no {}, so its sessions run the base image {base_image}: pi, git and certificates, \
                 and no compiler",
                crate::projectimage::recipe(root).display()
            ),
        );
    };
    if !docker_ok {
        return Finding::unknown(
            Check::Project,
            not_measured(
                &format!(
                    "whether {project}'s image {} is built needs the daemon",
                    resolved.image
                ),
                because,
            ),
        );
    }
    if machine.image_exists(&resolved.image) {
        return Finding::pass(
            Check::Project,
            format!(
                "{project}: {} is built from {}",
                resolved.image,
                build.recipe.display()
            ),
        );
    }
    Finding::information(
        Check::Project,
        format!(
            "{project}: {} is not built yet, so it will be built on the first session",
            resolved.image
        ),
    )
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    #[test]
    fn a_depth_prints_the_specs_word() {
        assert_eq!(Depth::Quick.as_str(), "quick");
        assert_eq!(Depth::Full.to_string(), "full");
    }

    #[test]
    fn the_report_prints_one_line_per_finding_and_its_tally() {
        let report = Report {
            depth: Depth::Quick,
            findings: vec![
                Finding::pass(Check::Docker, "the daemon answers"),
                Finding::fail(Check::Git, "git is old: upgrade git"),
                Finding::unknown(Check::Controller, "no health answer"),
                Finding::information(Check::Project, "no compiler"),
            ],
        };
        let text = report.render();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "doctor: quick");
        assert_eq!(lines[1], "docker: pass: the daemon answers");
        assert_eq!(lines[2], "git: fail: git is old: upgrade git");
        assert_eq!(lines[3], "controller: unknown: no health answer");
        assert_eq!(lines[4], "project: info: no compiler");
        assert_eq!(
            lines[5],
            "doctor: 4 findings: 1 pass, 1 fail, 1 unknown, 1 info"
        );
        assert_eq!(lines.len(), 6);
        // An information is counted in the tally and is not a failure: it is a fact, not a verdict (ADR-0123).
        assert!(report.failed());
        assert_eq!(report.failures().count(), 1);
        assert_eq!(report.findings[3].outcome, Outcome::Information);
        assert!(!report.findings[3].is_failure());
    }

    #[test]
    fn a_report_with_no_failure_exits_zero() {
        // ADR-0044's rule, as the exit code: "could not measure" is not a failure.
        let report = Report {
            depth: Depth::Quick,
            findings: vec![
                Finding::pass(Check::Docker, "the daemon answers"),
                Finding::unknown(Check::Controller, "no health answer"),
            ],
        };
        assert!(!report.failed());
        assert_eq!(report.failures().count(), 0);
    }

    #[test]
    fn the_controller_probe_passes_only_on_a_holosmith_health_answer() {
        let body = r#"{"name":"holosmith","version":"0.1.2","uptime_s":0,"machine_name":"local","draining":false}"#;
        let good = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port is bindable");
        let address = listener.local_addr().expect("the address is known");
        let thread = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0_u8; 512];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(good.as_bytes());
            }
        });
        let config = Config {
            control_listen: address,
            ..Config::default()
        };
        let finding = controller(&config);
        thread.join().expect("the answering thread finishes");
        assert_eq!(finding.outcome, Outcome::Pass, "{}", finding.sentence);
        assert!(finding.sentence.contains("0.1.2"), "{}", finding.sentence);

        let impostor = std::net::TcpListener::bind("127.0.0.1:0").expect("a port is bindable");
        let impostor_address = impostor.local_addr().expect("the address is known");
        let thread = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = impostor.accept() {
                let mut buffer = [0_u8; 512];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                );
            }
        });
        let config = Config {
            control_listen: impostor_address,
            ..Config::default()
        };
        let finding = controller(&config);
        thread.join().expect("the answering thread finishes");
        assert_eq!(finding.outcome, Outcome::Fail);
        assert!(
            finding.sentence.contains("GET /api/health"),
            "{}",
            finding.sentence
        );
    }

    #[test]
    fn a_merge_trial_that_cannot_run_is_not_a_verdict() {
        // The scratch path is a file, so the trial cannot make its directory: "could not measure" is not "this git
        // cannot merge" (ADR-0044's rule, one check over). The path is this test's own — `merge`'s is a counter's, so
        // no other test can delete it — and it is a file, not a directory, which is what `remove_file` is for.
        let blocker = std::env::temp_dir().join(format!(
            "holosmith-doctor-merge-blocker-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&blocker);
        std::fs::write(&blocker, "not a directory").expect("the blocker is writable");
        let finding = merge_at(Path::new("git"), true, &blocker);
        let _ = std::fs::remove_file(&blocker);
        assert_eq!(finding.outcome, Outcome::Unknown, "{}", finding.sentence);
        assert!(
            finding.sentence.contains("could not run"),
            "{}",
            finding.sentence
        );
    }

    #[test]
    fn a_docker_dependent_check_without_a_daemon_is_not_a_verdict() {
        let failed = not_measured(
            "the isolation needs a container",
            "the docker check above failed",
        );
        assert!(failed.contains("docker check"), "{failed}");
        // The reason this matters: the controller may run a `stub` backend on a machine with no daemon, and `doctor`
        // must still print its list rather than claiming a leak.
        let finding = network(
            &NoDaemon,
            &selftest::Names::fixed(),
            "image",
            false,
            "the docker check above failed",
        );
        assert_eq!(finding.outcome, Outcome::Unknown);
    }

    #[test]
    fn a_missing_image_names_the_build_and_the_key() {
        let finding = image_check(
            &NoDaemon,
            "holosmith-base:test",
            true,
            "the docker check above failed",
        );
        assert_eq!(finding.outcome, Outcome::Fail);
        assert!(
            finding.sentence.contains("holosmith-base:test"),
            "{}",
            finding.sentence
        );
        assert!(
            finding.sentence.contains("base_image"),
            "{}",
            finding.sentence
        );
        assert!(
            finding
                .sentence
                .contains("holosmith image build --base --force"),
            "the failure does not name the command that builds one: {}",
            finding.sentence
        );
    }

    /// A tool row's finding, in the sentences an operator can meet (ADR-0101, ADR-0102). The store is a path this test
    /// wrote, and the probe is a closure, so no arm needs a socket, a key or a daemon. The name carries no count: the
    /// pass arm gained a second sentence for the mode, and a count in a test's name is a line that drifts.
    #[test]
    fn a_tool_key_is_a_pass_a_fail_or_an_unknown_and_only_a_refusal_is_a_failure() {
        let dir =
            std::env::temp_dir().join(format!("holosmith-doctor-tool-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("secrets")).expect("the scratch store is creatable");
        let store = Store::new(dir.join("secrets").join("keys.toml"));
        let tool = key::tool("linear").expect("the table names linear");

        // No key stored: the MCP proxy's own 503 sentence, so the report and the session's refusal are one spelling
        // of one fact.
        let none = tool_key_from(&store, tool, Some(LinearMcp::Write), Ok(None), |_| {
            panic!("a machine with no key must not be probed")
        });
        assert_eq!(none.outcome, Outcome::Unknown);
        assert_eq!(none.sentence, mcpproxy::no_key_sentence("linear"));
        assert!(
            none.sentence.contains("key set linear"),
            "{}",
            none.sentence
        );

        // A store that cannot be read is the one failure a rotation can leave behind, and it names the path, the
        // error and the command that writes a readable one.
        let unreadable = tool_key_from(
            &store,
            tool,
            Some(LinearMcp::Write),
            Err("the key file's line 3 is not key = value".to_string()),
            |_| panic!("an unreadable store has no key to probe"),
        );
        assert_eq!(unreadable.outcome, Outcome::Fail, "{}", unreadable.sentence);
        assert!(
            unreadable
                .sentence
                .contains(&store.path().display().to_string()),
            "the failure does not name the store: {}",
            unreadable.sentence
        );
        assert!(
            unreadable.sentence.contains("not key = value"),
            "the failure does not carry the store's own error: {}",
            unreadable.sentence
        );
        assert!(
            unreadable.sentence.contains("key set linear"),
            "the failure names no fix: {}",
            unreadable.sentence
        );

        // A stored key that answers is the pass. It names what was asked and what answered, and then the second fact
        // the line exists for: the mode, and whether a session is configured at all — a key `off` never spends is a
        // key the host accepts and no session uses.
        let accepted = tool_key_from(
            &store,
            tool,
            Some(LinearMcp::Write),
            Ok(Some("lin_api_rotated".to_string())),
            |key| {
                assert_eq!(key, "lin_api_rotated", "the probe spends the stored key");
                Probe::Status {
                    status: 200,
                    endpoint: "/mcp",
                }
            },
        );
        assert_eq!(accepted.outcome, Outcome::Pass, "{}", accepted.sentence);
        for said in [
            "200",
            "POST /mcp",
            "mcp.linear.app",
            "[linear] mcp is write",
            "the next tool call of a session that may reach the proxy spends one this host accepts",
        ] {
            assert!(
                accepted.sentence.contains(said),
                "the pass does not name {said}: {}",
                accepted.sentence
            );
        }
        // Both configured modes pass and both name their own word: `readonly` is not a lesser pass, and a sentence
        // hardcoded to `write` would be wrong on the endpoint half the operators choose.
        for mode in [LinearMcp::ReadOnly, LinearMcp::Write] {
            let configured = tool_key_from(
                &store,
                tool,
                Some(mode),
                Ok(Some("lin_api_rotated".to_string())),
                |_| Probe::Status {
                    status: 200,
                    endpoint: "/mcp",
                },
            );
            assert_eq!(configured.outcome, Outcome::Pass, "{}", configured.sentence);
            assert!(
                configured
                    .sentence
                    .contains(&format!("[linear] mcp is {}", mode.as_str())),
                "the pass does not name the configured mode: {}",
                configured.sentence
            );
        }
        // `off` is still a pass for the key and says what it is worth to a session: nothing until a mode configures
        // one. This is the arm whose absence produced a line claiming a session's next tool call on a machine where no
        // session had a Linear server.
        let unconfigured = tool_key_from(
            &store,
            tool,
            Some(LinearMcp::Off),
            Ok(Some("lin_api_rotated".to_string())),
            |_| Probe::Status {
                status: 200,
                endpoint: "/mcp",
            },
        );
        assert_eq!(
            unconfigured.outcome,
            Outcome::Pass,
            "{}",
            unconfigured.sentence
        );
        for said in [
            "200",
            "POST /mcp",
            "mcp.linear.app",
            "[linear] mcp is off",
            "this machine configures no session with it",
            "readonly or write is what configures a session",
        ] {
            assert!(
                unconfigured.sentence.contains(said),
                "the off pass does not name {said}: {}",
                unconfigured.sentence
            );
        }
        assert!(
            !unconfigured.sentence.contains("next tool call"),
            "an off machine configures no session to spend the key: {}",
            unconfigured.sentence
        );

        // 401 and 403 are the two statuses that are a verdict about the key: revoked or wrong.
        for status in [401, 403] {
            let refused = tool_key_from(
                &store,
                tool,
                Some(LinearMcp::Write),
                Ok(Some("lin_api_old".to_string())),
                |_| Probe::Status {
                    status,
                    endpoint: "/mcp",
                },
            );
            assert_eq!(refused.outcome, Outcome::Fail, "{}", refused.sentence);
            assert!(
                refused.sentence.contains(&status.to_string()),
                "the failure does not name the status: {}",
                refused.sentence
            );
            assert!(
                refused.sentence.contains("key set linear"),
                "the failure names no fix: {}",
                refused.sentence
            );
        }

        // Every other status is not a verdict about the key, so it must not change the exit code: a 404 on the
        // endpoint or a 500 from the host says nothing about whether this machine's key is good.
        for status in [400, 404, 500, 503] {
            let unclear = tool_key_from(
                &store,
                tool,
                Some(LinearMcp::Write),
                Ok(Some("lin_api_rotated".to_string())),
                |_| Probe::Status {
                    status,
                    endpoint: "/mcp",
                },
            );
            assert_eq!(unclear.outcome, Outcome::Unknown, "{}", unclear.sentence);
            assert!(!unclear.is_failure());
            assert!(
                unclear.sentence.contains(&status.to_string()),
                "the line does not say what answered: {}",
                unclear.sentence
            );
        }

        // And a measurement that never happened is unknown, carrying the sentence of what stopped it.
        let stopped = tool_key_from(
            &store,
            tool,
            Some(LinearMcp::Write),
            Ok(Some("lin_api_rotated".to_string())),
            |_| Probe::Unmeasured("the host did not answer before the proxy's bound".to_string()),
        );
        assert_eq!(stopped.outcome, Outcome::Unknown, "{}", stopped.sentence);
        assert!(
            stopped.sentence.contains("before the proxy's bound"),
            "the line does not say why it was not measured: {}",
            stopped.sentence
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A row that is not Linear's carries no mode, so its pass names the key and what a tool call spends, and says
    /// nothing about `[linear] mcp` — that key and its word are a fact about Linear's row (ADR-0102 D1). The row is
    /// synthetic, `mcpproxy`'s `NO_ENDPOINT` pattern, because `key::TOOLS` has one entry today and the assertion is
    /// about the second one.
    #[test]
    fn a_tool_row_that_is_not_linear_says_nothing_about_a_mode() {
        const OTHER: Tool = Tool {
            id: "github",
            host: "example.invalid",
            auth: key::Auth::Bearer,
            endpoints: &["/mcp"],
        };
        let dir = std::env::temp_dir().join(format!(
            "holosmith-doctor-tool-key-mode-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("secrets")).expect("the scratch store is creatable");
        let store = Store::new(dir.join("secrets").join("keys.toml"));
        let config = Config::default();
        assert_eq!(
            linear_mode(&config, &OTHER),
            None,
            "a row that is not linear's has no [linear] mcp"
        );
        let row = key::tool("linear").expect("the table names linear");
        assert_eq!(
            linear_mode(&config, row),
            Some(config.linear.mcp),
            "linear's row is the one the machine's mode is about"
        );
        let accepted = tool_key_from(
            &store,
            &OTHER,
            linear_mode(&config, &OTHER),
            Ok(Some("ghp_rotated".to_string())),
            |key| {
                assert_eq!(key, "ghp_rotated", "the probe spends the stored key");
                Probe::Status {
                    status: 200,
                    endpoint: "/mcp",
                }
            },
        );
        assert_eq!(accepted.outcome, Outcome::Pass, "{}", accepted.sentence);
        for said in [
            "the stored github key answered 200 for POST /mcp on example.invalid",
            "the next tool call of a session that may reach the proxy spends one this host accepts",
        ] {
            assert!(
                accepted.sentence.contains(said),
                "the pass does not name {said}: {}",
                accepted.sentence
            );
        }
        for absent in ["[linear] mcp", "Linear", "mcp is"] {
            assert!(
                !accepted.sentence.contains(absent),
                "a row with no mode names one ({absent}): {}",
                accepted.sentence
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// This machine's Linear configuration, in the answers an operator can meet, and the reason the missing key is a
    /// **failure** rather than an unknown (ADR-0157). Every arm is a function of the mode and the store's read, so no
    /// arm needs a socket, a key, a daemon or a network — which is the property the check was built for: a `linear` line
    /// that had to probe a host would be [`tool_key`]'s second copy.
    #[test]
    fn a_linear_configuration_is_an_unknown_a_fail_or_a_pass_by_what_is_configured() {
        let dir =
            std::env::temp_dir().join(format!("holosmith-doctor-linear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("secrets")).expect("the scratch store is creatable");
        let store = Store::new(dir.join("secrets").join("keys.toml"));

        // `off` configures nothing, so there is no verdict to give — and a stored key does not change that: the mode is
        // the fact this line is about, and a key nothing is configured to spend is worth nothing to a session.
        for stored in [Ok(None), Ok(Some("lin_api_rotated".to_string()))] {
            let off = linear_finding(LinearMcp::Off, &store, stored);
            assert_eq!(off.outcome, Outcome::Unknown, "{}", off.sentence);
            assert!(!off.is_failure(), "{}", off.sentence);
            for said in [
                "[linear] mcp is off",
                "no key to spend",
                "readonly or write",
            ] {
                assert!(
                    off.sentence.contains(said),
                    "the off line does not name {said}: {}",
                    off.sentence
                );
            }
        }

        // Configured with no key: the failure. It names the mode, the address every session's agent is pointed at, the
        // proxy's own 503, and what a session does with it — the three facts that make it actionable rather than a
        // verdict about a container.
        for mode in [LinearMcp::ReadOnly, LinearMcp::Write] {
            let url = mcpproxy::url(mode).expect("the tool table names an endpoint for both modes");
            let missing = linear_finding(mode, &store, Ok(None));
            assert_eq!(missing.outcome, Outcome::Fail, "{}", missing.sentence);
            let mut wanted = vec![
                format!("[linear] mcp is {}", mode.as_str()),
                url,
                mcpproxy::no_key_sentence("linear"),
                "503".to_string(),
                "not marked error".to_string(),
                "Internet access off".to_string(),
            ];
            for said in wanted.drain(..) {
                assert!(
                    missing.sentence.contains(&said),
                    "the failure does not name {said}: {}",
                    missing.sentence
                );
            }
        }

        // Configured with a key: the pass, and it defers the key's validity rather than claiming it — `tool-key` is the
        // line that asked the host.
        for mode in [LinearMcp::ReadOnly, LinearMcp::Write] {
            let url = mcpproxy::url(mode).expect("the tool table names an endpoint for both modes");
            let configured = linear_finding(mode, &store, Ok(Some("lin_api_rotated".to_string())));
            assert_eq!(configured.outcome, Outcome::Pass, "{}", configured.sentence);
            for said in [
                format!("[linear] mcp is {}", mode.as_str()),
                url,
                "tool-key".to_string(),
            ] {
                assert!(
                    configured.sentence.contains(&said),
                    "the pass does not name {said}: {}",
                    configured.sentence
                );
            }
            assert!(
                !configured.sentence.contains("503"),
                "a stored key is not a 503: {}",
                configured.sentence
            );
        }

        // A store this build cannot read is **not measured**, naming the path and the line that reports it: the report's
        // one failure for one cause is `tool-key`'s, and two failures over one unreadable file would be two sentences an
        // operator could fix in one place.
        let unreadable = linear_finding(
            LinearMcp::Write,
            &store,
            Err("the key file's line 3 is not key = value".to_string()),
        );
        assert_eq!(
            unreadable.outcome,
            Outcome::Unknown,
            "{}",
            unreadable.sentence
        );
        for said in [
            store.path().display().to_string(),
            "not key = value".to_string(),
            "tool-key".to_string(),
        ] {
            assert!(
                unreadable.sentence.contains(&said),
                "the unmeasured line does not name {said}: {}",
                unreadable.sentence
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A machine whose container questions all answer "nothing there" — the daemon-less half of a machine.
    struct NoDaemon;

    impl Machine for NoDaemon {
        fn running(&self, _name: &str) -> bool {
            false
        }

        fn image_pi(&self, _image: &str) -> Result<String, String> {
            Err("no such image".to_string())
        }

        fn image_labels(&self, _image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
            Ok(None)
        }

        fn selftest(&self, _names: &selftest::Names, _image: &str) -> selftest::Outcome {
            selftest::Outcome::Unknown("no image".to_string())
        }

        fn image_exists(&self, _image: &str) -> bool {
            false
        }
    }

    /// The same machine with every image there, which is the only difference the pass arm has.
    struct Built;

    impl Machine for Built {
        fn running(&self, _name: &str) -> bool {
            false
        }

        fn image_pi(&self, _image: &str) -> Result<String, String> {
            Ok(crate::pins::pi_version().to_string())
        }

        fn image_labels(&self, _image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
            Ok(Some(BTreeMap::new()))
        }

        fn selftest(&self, _names: &selftest::Names, _image: &str) -> selftest::Outcome {
            selftest::Outcome::Passed
        }

        fn image_exists(&self, _image: &str) -> bool {
            true
        }
    }

    /// One finding per project, sorted by name, and **nothing fails** — the acceptance's three arms (ADR-0123).
    ///
    /// The daemon question is the machine's, so the two answers are two `Machine` values rather than two runs: what
    /// is measured here is the arm, not a daemon.
    #[test]
    fn a_projects_image_is_one_information_per_project_and_never_a_failure() {
        let dir =
            std::env::temp_dir().join(format!("holosmith-doctor-projects-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let projects = dir.join("projects");
        // Sorted order is the assertion, and it is not the order they were made in.
        for name in ["zeta", "alpha"] {
            std::fs::create_dir_all(projects.join(name)).expect("the project is creatable");
        }
        std::fs::create_dir_all(projects.join("beta").join("docker"))
            .expect("the recipe's directory is creatable");
        std::fs::write(
            projects
                .join("beta")
                .join(crate::projectimage::DEFAULT_RECIPE),
            b"FROM holosmith-base:0.1.0\n",
        )
        .expect("the recipe is writable");
        // An empty recipe: the create refuses it, and this report says so without failing.
        std::fs::create_dir_all(projects.join("gamma").join("docker"))
            .expect("the recipe's directory is creatable");
        std::fs::write(
            projects
                .join("gamma")
                .join(crate::projectimage::DEFAULT_RECIPE),
            b"",
        )
        .expect("the recipe is writable");
        // The build's own directory, which is not a project.
        std::fs::create_dir_all(
            projects
                .join(crate::worktree::WORKTREES)
                .join("0123456789abcdef"),
        )
        .expect("the worktree directory is creatable");
        let config = Config {
            projects_root: projects.clone(),
            base_image: "holosmith-base:0.1.0".to_string(),
            ..Config::default()
        };

        // 1. The daemon did not answer: the two recipes have no verdict, and the two projects without one are
        //    facts that need no daemon.
        let unmeasured = project_images(&config, &NoDaemon, false, "the docker check above failed");
        let outcomes: Vec<Outcome> = unmeasured.iter().map(|finding| finding.outcome).collect();
        assert_eq!(
            outcomes,
            [
                Outcome::Information,
                Outcome::Unknown,
                Outcome::Information,
                Outcome::Information
            ],
            "{}",
            unmeasured
                .iter()
                .map(|finding| finding.to_string())
                .collect::<Vec<String>>()
                .join("\n")
        );
        assert!(unmeasured.iter().all(|finding| !finding.is_failure()));
        // Sorted by project name, so the report is the same report twice. The sentence names its project —
        // first in every arm but the unmeasured one, whose `not_measured` clause leads with the question.
        for (finding, project) in unmeasured.iter().zip(["alpha", "beta", "gamma", "zeta"]) {
            assert!(
                finding.sentence.contains(project),
                "{} does not name {project}",
                finding.sentence
            );
        }
        assert!(
            unmeasured[0].sentence.contains("holosmith-base:0.1.0")
                && unmeasured[0].sentence.contains("no compiler"),
            "the no-recipe arm does not say which image runs and what it lacks: {}",
            unmeasured[0].sentence
        );
        assert!(
            unmeasured[2].sentence.contains("docker/Dockerfile"),
            "the unusable recipe does not name its path: {}",
            unmeasured[2].sentence
        );

        // 2. A daemon that answers and has not built the recipe: an information that says when it will be.
        let unbuilt = project_images(&config, &NoDaemon, true, "the docker check above failed");
        assert!(
            unbuilt
                .iter()
                .all(|finding| finding.outcome == Outcome::Information),
            "{}",
            unbuilt
                .iter()
                .map(|finding| finding.to_string())
                .collect::<Vec<String>>()
                .join("\n")
        );
        assert!(
            unbuilt[1]
                .sentence
                .contains("will be built on the first session"),
            "the unbuilt arm does not say when it is built: {}",
            unbuilt[1].sentence
        );

        // 3. A daemon that answers and has the image: the recipe is a pass carrying the tag, and nothing else moved.
        let answered = project_images(&config, &Built, true, "the docker check above failed");
        assert_eq!(answered[1].outcome, Outcome::Pass);
        assert!(
            answered[1].sentence.contains("hs-beta:"),
            "the pass does not carry the tag: {}",
            answered[1].sentence
        );

        // 4. A projects root that is not there has no projects, which is no finding and not a failure.
        let missing = Config {
            projects_root: dir.join("no-projects-here"),
            ..config
        };
        assert!(project_images(&missing, &Built, true, "unused").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
