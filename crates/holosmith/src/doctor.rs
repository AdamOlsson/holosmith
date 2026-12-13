//! `doctor`: whether this machine is fit to run sessions (spec item 10 §1 and §7, V2).
//!
//! The command is two depths of **one list**, because that is how the spec uses it: `doctor --quick` is what
//! `scripts/deploy.sh`'s preflight phase runs and what the unit file runs as `ExecStartPre` (item 10 §5), and
//! `doctor --full`
//! is item 10 §7 — run *after* the deploy, once the machine is already serving — which adds the egress
//! self-test (whose bare probe **is** the network-off probe, ADR-0044/ADR-0046), the proxies' state, the pi
//! version and labels of the image `base_image` names, one line per tool row saying whether the key this
//! machine stores for it still answers ([`tool_key`], ADR-0101), and one line saying whether this machine's Linear
//! configuration has a key to spend at all ([`linear`], ADR-0157). Both depths end with one line per project saying
//! which image its sessions run ([`project_images`], ADR-0123).
//!
//! Three rules hold the design together:
//!
//! - **The preflight's three checks are reused, not re-implemented.** They are [`crate::preflight`]'s report,
//!   printed here; `serve` refuses on the same sentences (ADR-0028).
//! - **Only a failure changes the exit code.** An [`Outcome::Unknown`] is "this check did not produce a verdict
//!   about whether `serve` may run here", and its sentence says what was missing and what does need it. That is
//!   ADR-0044's rule for the self-test, applied to a machine with no systemd and no Tailscale daemon — where
//!   `serve` by hand is a supported way to run (ADR-0054). The tool-key check leans on it again: a host that
//!   answered 404, a TLS client that could not start and a machine with no key stored are all "not measured",
//!   and only a 401 or a 403 is a failure. The `linear` check is the one failure that is a **missing** value rather
//!   than a refused one: a mode a session is configured with and no key at all is a machine doing something it cannot
//!   do, so it is measured and it fails (ADR-0157). An [`Outcome::Information`] is the fourth word and not a third
//!   verdict: it is a fact an operator is better off knowing — a project whose sessions have no compiler — printed
//!   without claiming anything about whether the machine may run (ADR-0123).
//! - **`doctor` starts nothing that outlives it.** The self-test removes its own network and probe container,
//!   the image question is a `docker run --rm --network none`, and the proxies are *read*, not started. There is
//!   no unit file to write: `ExecStartPre=holosmith doctor --quick` is the line, and this story's contract
//!   is the exit code and one actionable line per failure.
//!
//! The one check that is a measurement rather than a question is [`merge`] — V2's "`git merge-tree --write-tree`
//! exits 0 for a clean merge and 1 with paths for a conflict" — and it runs on a throwaway repository under
//! `std::env::temp_dir()`, which is the only way to answer it without owning a project.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::agent;
use crate::config::{Config, LinearMcp, Role};
use crate::container::PROXY_ALIAS;
use crate::db;
use crate::docker::Docker;
use crate::images::{Expectation, Kind};
use crate::key::{self, KEY_PROXY_ALIAS, Store, Tool};
use crate::mcpproxy::{self, Probe};
use crate::preflight::{self, Check, Finding, Outcome};
use crate::proxies;
use crate::release::{self, Release};
use crate::schema::{self, Verdict};
use crate::selftest;

/// Where systemd says it is running: a directory, not a process table, because that is the fact a script can
/// read without a subprocess (and `/proc/1/comm` can be `bwrap` or `tini` for reasons that are not "no systemd").
pub const SYSTEMD_DIR: &str = "/run/systemd/system";

/// The three files the merge trial writes, so the cleanup is a directory and not a list.
const MERGE_FILE: &str = "base.txt";
const MERGE_ADDED: &str = "added.txt";

/// How much of the report the operator asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    /// The list `serve` refuses on and `ExecStartPre` runs: no container, no daemon beyond `_ping`.
    Quick,
    /// Everything `Quick` has, plus the self-test, the proxies and the image's pi version.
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

/// The external programs and paths the checks read, as a seam.
///
/// [`preflight::Tools`] is embedded rather than copied, because the preflight's three checks are the same three
/// `serve` runs: one list of shims, one behaviour. The two additions are doctor's own question — `tailscale`
/// is a program, and systemd is a directory — and both are a `PathBuf` for `preflight::Tools`'s reason: a test
/// points them at what it wrote, because this crate denies `unsafe` and so cannot set `PATH`.
///
/// The last three are the install's own paths, and they are a seam for a different reason: the tree `perms` reads is
/// the tree the *caller* installed. `scripts/deploy.sh --root DIR` writes under `DIR` and `--config PATH` writes the
/// config at that path, so a check that spelled the paths itself would compare the host's real install against a
/// run's own tree and hand the operator a `chmod` on a file the run never wrote.
#[derive(Debug, Clone)]
pub struct Tools {
    pub preflight: preflight::Tools,
    pub tailscale: PathBuf,
    pub systemd: PathBuf,
    /// The config file the install wrote: `--config`'s path, or `<home>/.config/holosmith.toml`.
    pub config_path: PathBuf,
    /// The root the release tree hangs off — `<root>/releases` and `<root>/current` are below it — because
    /// [`crate::release::Release::at`] takes that root and not the `releases` directory.
    pub release_root: PathBuf,
    /// The unit file, beside the config: where the release finding reads the `ExecStart=` that says what systemd runs.
    pub unit_path: PathBuf,
}

impl Default for Tools {
    fn default() -> Self {
        let root = crate::paths::Root::resolve(None, None);
        Self {
            preflight: preflight::Tools::default(),
            tailscale: PathBuf::from("tailscale"),
            systemd: PathBuf::from(SYSTEMD_DIR),
            config_path: root.config_file(),
            release_root: root.path().to_path_buf(),
            unit_path: root.unit(),
        }
    }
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
    /// The same read `holosmith image build --product` makes, reached through [`crate::images::Images`]'s `Docker` impl
    /// rather than through a second copy of the `docker image inspect` call — one reader, so the label step's
    /// skip rule and this check cannot disagree about what an image says.
    fn image_labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String>;

    /// The network self-test, whose bare probe is the network-off probe (ADR-0044/ADR-0046).
    ///
    /// The names come from the run's own config ([`selftest::Names`]), because a smoke run's probes and proxies carry
    /// its prefix and a machine's own do not.
    fn selftest(&self, names: &selftest::Names, image: &str) -> selftest::Outcome;

    /// Whether an image is on the daemon ([`Docker::image_exists`]).
    ///
    /// The whole currency question for a project's image, and the reason no label is read: the tag is a content
    /// address over the project's recipe and the base image's tag ([`crate::projectimage`]), so "is that tag there"
    /// is the answer and an absent one is an ordinary "not built yet" rather than an error.
    fn image_exists(&self, image: &str) -> bool;
}

impl Machine for Docker {
    fn running(&self, name: &str) -> bool {
        Docker::running(self, name)
    }

    fn image_pi(&self, image: &str) -> Result<String, String> {
        agent::version_of(self, image)
    }

    fn image_labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
        <Docker as crate::images::Images>::labels(self, image)
    }

    fn selftest(&self, names: &selftest::Names, image: &str) -> selftest::Outcome {
        selftest::run(self, names, image)
    }

    fn image_exists(&self, image: &str) -> bool {
        Docker::image_exists(self, image)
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

/// The deploy's reading of the quick list, which is `doctor --quick --deploy`.
///
/// **The list is the quick list; the reading is what an install does with it.** Three failures are things the deploy
/// itself repairs, so they are not refusals there: a held port, because a deploy legitimately runs on a machine that is
/// already serving and the spec promises re-running is safe; a wrong mode or owner in the install tree, because step 2
/// is what writes it; and a `current` that does not resolve, because step 5 plants the release and points `current` at
/// it. Every other failure refuses — a machine with no daemon cannot be installed onto.
///
/// It lives here rather than in `deploy` because it is a reading of **these** checks, and the alternative was two
/// places that decide which finding matters: `doctor`'s own exit code fails all three, on purpose, because
/// `ExecStartPre` runs before a start where a held port is a refused boot (ADR-0058, ADR-0084).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deploy {
    /// The quick list, with the disk question re-asked when the data root does not exist yet.
    pub report: Report,
    /// The path the disk question was measured on, when it was not the data root — a fresh host's, where the data
    /// root is the thing the deploy has not created yet.
    pub measured_disk: Option<PathBuf>,
}

impl Deploy {
    /// The finding that refuses the install: the first failure that is not one of the three the deploy repairs.
    ///
    /// One finding rather than a count, because a deploy stops at the first and the sentence it prints is that
    /// finding's own, verbatim (ADR-0028, ADR-0054).
    pub fn refused(&self) -> Option<&Finding> {
        self.report
            .findings
            .iter()
            .find(|finding| finding.is_failure() && !is_remark(finding.check))
    }

    /// The failures the deploy repairs later in its own run, in the order the report prints them.
    pub fn remarks(&self) -> impl Iterator<Item = &Finding> {
        self.report
            .findings
            .iter()
            .filter(|finding| finding.is_failure() && is_remark(finding.check))
    }

    /// The report, then one line naming the checks this reading records rather than refuses.
    ///
    /// The line is what makes the exit code readable: the findings above it are `fail` on purpose, and a reader who
    /// did not know which of them an install repairs would take them for the reason a deploy refused when the reason
    /// was something else.
    ///
    /// A check is named **once**, however many findings it answered, because a reader needs the word that is a
    /// remark rather than a count of the lines.
    pub fn render(&self) -> String {
        let mut text = self.report.render();
        let mut remarks: Vec<&str> = Vec::new();
        for finding in self.remarks() {
            let word = finding.check.as_str();
            if !remarks.contains(&word) {
                remarks.push(word);
            }
        }
        if !remarks.is_empty() {
            // A `String` cannot fail to be written to, which is why this is not a `?`.
            let _ = writeln!(text, "doctor: deploy: remarks: {}", remarks.join(", "));
        }
        text
    }
}

/// Whether a failure is one the deploy repairs, so its own step is where it belongs rather than a refusal.
fn is_remark(check: Check) -> bool {
    matches!(check, Check::Ports | Check::Perms | Check::Release)
}

/// The quick list read the way an install reads it: `doctor --quick --deploy`'s report, and `deploy`'s step 1.
///
/// Two things happen here that plain `--quick` does not do, and neither is a second check: the disk question is
/// re-asked against the nearest existing ancestor when the data root does not exist yet, and the three repairable
/// failures are the caller's to read as remarks ([`Deploy::refused`], [`Deploy::remarks`]).
pub fn deploy(config: &Config, tools: &Tools, machine: &dyn Machine) -> Deploy {
    let mut report = run(config, Depth::Quick, tools, machine);
    let mut measured_disk = None;
    // `preflight::disk` answers `unknown` for a data root that does not exist yet, which is exactly the **first**
    // deploy's situation — the run the floor is for. So an unknown disk finding is re-asked against the nearest
    // existing ancestor: the same check, an honest subject. The line says which path was measured, because a reader
    // who asked about `/var/lib/holosmith/data` and was told `/` is a different fact from one who was not told.
    if let Some(index) = report
        .findings
        .iter()
        .position(|finding| finding.check == Check::Disk && finding.outcome == Outcome::Unknown)
        && let Some((path, finding)) = disk_of_the_nearest_ancestor(config, tools)
    {
        report.findings[index] = finding;
        measured_disk = Some(path);
    }
    Deploy {
        report,
        measured_disk,
    }
}

/// The disk check asked about the nearest directory that exists, and that path.
///
/// One ancestor at a time so the answer is the filesystem the data root will land on rather than "somewhere"; a
/// path with no existing ancestor at all (`/` always exists, so this is unreachable in practice) answers `None`
/// and the finding stays `unknown`, which is the honest third verdict rather than a guess.
fn disk_of_the_nearest_ancestor(config: &Config, tools: &Tools) -> Option<(PathBuf, Finding)> {
    let mut probe = config.data_root.clone();
    while !probe.exists() {
        if !probe.pop() {
            return None;
        }
    }
    let mut asking = config.clone();
    asking.data_root.clone_from(&probe);
    preflight::report_with(&asking, &tools.preflight)
        .into_iter()
        .find(|finding| finding.check == Check::Disk)
        .map(|finding| (probe, finding))
}

/// Run the checks `depth` names, in the order the report prints them.
///
/// The order is the operator's: the machine's init, then the three `serve` refuses on (with V2's merge trial
/// beside git), then disk, Tailscale, the ports, the database, the release tree, the installed paths' modes and one
/// finding per project; `--full` appends the container questions. A **hub** is not asked the Docker or git questions
/// at all — `scripts/deploy.sh --role hub` runs this list "without the Docker and git checks", because a hub runs no
/// sessions — while disk, Tailscale, ports, the database, the release tree, the permissions and the projects still
/// belong to it (a hub has a data root, a release tree and a projects root too).
pub fn run(config: &Config, depth: Depth, tools: &Tools, machine: &dyn Machine) -> Report {
    let mut findings = vec![systemd(&tools.systemd)];
    let mut docker_ok = false;
    for finding in preflight::report_with(config, &tools.preflight) {
        match finding.check {
            Check::Docker | Check::Git if config.role == Role::Hub => continue,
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
    // Why a container question has no verdict, in the words the report can stand behind: a `hub` is not asked them
    // at all (item 10 §6), and a server whose daemon did not answer is a different fact. Saying "the docker check
    // above failed" on a hub would name a line the report does not have. It is computed here because `--quick`
    // asks it too: a project's image is a daemon question.
    let because = if config.role == Role::Hub {
        "a hub runs no sessions, so item 10 §6 asks it no Docker question"
    } else {
        "the docker check above failed"
    };
    findings.push(tailscale(&tools.tailscale));
    // Item 10's two moments: `--quick` runs before a start, when a free port is the pass, and `--full` runs
    // after one, when the control port is held by this machine's own `serve` — so "serving" is what a port in
    // use means there, and it is measured once, by the health endpoint, for both ports.
    let serving = (depth == Depth::Full).then(|| health_answers(config.control_listen));
    findings.extend(ports(config, serving));
    findings.push(database(config));
    findings.push(release_tree(&tools.release_root, &tools.unit_path));
    findings.push(perms(config, tools));
    // One finding per project, in **both** depths: which image a project's sessions run is what the next create is
    // about to use, and `--quick` is the list `serve` refuses on and the unit's `ExecStartPre`. None of them can be
    // a failure — a project with no recipe runs the base image and one with an unbuilt recipe is built on its first
    // session — so they never refuse a boot (ADR-0123).
    findings.extend(project_images(config, machine, docker_ok, because));
    // The record a delete keeps, after the projects: ten sessions a project and no other way to see them, so the
    // line names the directory and what it costs. A fact and never a refusal — the corpus is prunable by hand and
    // `serve` does not care about it.
    findings.push(archive(config));
    if depth == Depth::Full {
        // `openssl` is the first `--full` question, and it is **not** asked by `--quick`: `--quick` is the unit's
        // `ExecStartPre` (item 10 §5), and a machine whose `holosmith proxy key` cannot run must still boot.
        // See [`openssl`].
        findings.push(openssl(&tools.preflight.openssl));
        let image = config.base_image.as_str();
        let isolation = selftest::Names::of(config);
        findings.push(network(machine, &isolation, image, docker_ok, because));
        // The proxies by the names this run's config composes, so a smoke run's `doctor` looks at its own
        // (`smoke_hs_egress`) rather than at the machine's.
        let names = proxies::names(config);
        findings.push(proxy(machine, &names[0], PROXY_ALIAS, docker_ok, because));
        findings.push(proxy(
            machine,
            &names[1],
            KEY_PROXY_ALIAS,
            docker_ok,
            because,
        ));
        findings.push(proxy(
            machine,
            &names[2],
            crate::mcpproxy::MCP_PROXY_ALIAS,
            docker_ok,
            because,
        ));
        findings.push(image_check(machine, image, docker_ok, because));
        // One finding per tool row, after the container questions so those stay contiguous. A stored tool key is a
        // value `serve` reads per request, so whether it still answers is the one fact a rotation cannot show
        // without a session: `doctor --full` asks it here (ADR-0101).
        for tool in key::TOOLS {
            findings.push(tool_key(config, tool));
        }
        // …and then the other half of the same credential, which is a question about this machine's configuration
        // rather than about the stored value: a mode a session is configured with and no key to spend answers every
        // Linear call `503` (ADR-0157). No daemon, no `openssl` and no network: it reads the config and the store.
        findings.push(linear(config));
    }
    Report { depth, findings }
}

/// How much disk the sessions' record holds, named once so a corpus nothing else reads is not invisible disk.
///
/// A `Pass` in both depths: the archive is not a requirement (`serve` never reads it), and a project with none is a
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
/// **`--full` only**, and that is a decision rather than an ordering accident: `doctor --quick` is the unit's
/// `ExecStartPre` (item 10 §5), so a check there refuses a boot. A machine with no `openssl` still serves: the key
/// proxy answers `502` for the one route that needs a certificate, and nothing else on a request path asks for one.
/// `--full` is item 10 §7's post-deploy moment, which is where "is everything an operator will expect actually
/// there" belongs.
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
/// **`--full` only.** `--quick` is the unit's `ExecStartPre` (item 10 §5), so a check there refuses a boot, and a
/// machine whose stored key is refused runs sessions that never call a tool — the key is not a machine requirement,
/// and it is nobody's boot to refuse.
///
/// A **hub** is asked nothing: it runs no sessions, so nothing on it spends a tool key, and this function returns
/// before it reads the store or touches the network. The sentence says that in this check's own words rather than in
/// the container checks' — whether a stored key answers is measured on a server with no session, so a reason borrowed
/// from them would contradict the fact this line reports.
fn tool_key(config: &Config, tool: &Tool) -> Finding {
    if config.role == Role::Hub {
        return Finding::unknown(
            Check::ToolKey,
            not_measured(
                &format!("whether the stored {} key still answers", tool.id),
                "a hub runs no sessions, so nothing on it spends a tool key",
            ),
        );
    }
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
/// one line and no request, and a hub is neither (see [`tool_key`]). `stored` carries the store's own `Err` so the
/// first arm is the readable sentence a missing permission needs.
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
/// agent is given the server (`mcpproxy::client_config`, and the same word `DockerBackend` joins the proxy by), so a
/// mode that is not `off` with no key stored is a machine every Linear tool call of every session answers `503` on —
/// while the session itself goes on unharmed after the failed call, which is why nothing else on the machine refuses
/// over it (ADR-0100, ADR-0157).
///
/// **A pure function of the config and the store.** No daemon, no `openssl`, no network, no runtime: the key's
/// validity is [`tool_key`]'s measurement, and repeating it here would be two probes of one key and two sentences that
/// could disagree. What this line adds is the half `tool-key` cannot see — a machine configured to do something it has
/// no credential to do.
///
/// **`--full` only**, for [`tool_key`]'s reason: `--quick` is the unit's `ExecStartPre`, and a configured mode with no
/// key still serves, so it is nobody's boot to refuse.
///
/// The arms are in [`linear_finding`]'s table, which is also where the store's read is turned into a sentence.
fn linear(config: &Config) -> Finding {
    if config.role == Role::Hub {
        return Finding::unknown(
            Check::Linear,
            not_measured(
                "whether this machine's Linear configuration has a key to spend",
                "a hub runs no sessions, so it configures none with Linear",
            ),
        );
    }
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
/// a machine doing something it cannot do. The deploy reads it as a remark rather than a refusal for `tool-key`'s
/// reason (ADR-0101 D2): the fix is `holosmith key set linear`, and re-deploying is not.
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

/// Whether this machine has systemd, where "not there" is a fact rather than a failure.
/// `/run/systemd/system` exists exactly while systemd is the init, and its absence is the supported way to run
/// `serve` by hand (AGENTS.md says so). `scripts/deploy.sh`'s install is where systemd becomes a prerequisite,
/// and that phase is where the refusal belongs — refusing here would make `doctor` unrunnable on the machine that
/// runs no systemd and serves perfectly well.
fn systemd(dir: &Path) -> Finding {
    if dir.is_dir() {
        return Finding::pass(
            Check::Systemd,
            format!(
                "{} is there, so systemd is this machine's init",
                dir.display()
            ),
        );
    }
    Finding::unknown(
        Check::Systemd,
        format!(
            "{} is not there, so this machine has no systemd: `serve` by hand is supported and needs none, and \
             `scripts/deploy.sh` is where systemd becomes a prerequisite",
            dir.display()
        ),
    )
}

/// Whether Tailscale is installed, its daemon answers, and the node is logged in.
///
/// Three outcomes and a real failing arm: a daemon that answers "logged out" is a machine an operator can fix
/// with one command, and it is measured rather than inferred. A daemon that does not answer is *unknown*, not a
/// failure — a machine reached only on the LAN does not need Tailscale (ADR-0054).
fn tailscale(tailscale: &Path) -> Finding {
    let output = match Command::new(tailscale).args(["status", "--json"]).output() {
        Ok(output) => output,
        Err(error) => {
            return Finding::unknown(
                Check::Tailscale,
                format!(
                    "the tailscale CLI is not runnable ({error}): a machine reached only on the LAN does not need \
                     it, and a hub's phone access and `tailscale serve` do (spec items 10 §6 and 11)"
                ),
            );
        }
    };
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let said = if said.is_empty() {
            format!("exit {}", output.status.code().unwrap_or(-1))
        } else {
            said
        };
        return Finding::unknown(
            Check::Tailscale,
            format!(
                "the tailscale daemon did not answer ({said}): `serve` by hand does not need it, and a hub's \
                 phone access does — start it with `sudo systemctl start tailscaled` when this machine is to be \
                 reached off-LAN"
            ),
        );
    }
    match backend_state(&String::from_utf8_lossy(&output.stdout)).as_deref() {
        Some("Running") => Finding::pass(
            Check::Tailscale,
            "`tailscale status` reports a logged-in node",
        ),
        Some(state) => Finding::fail(
            Check::Tailscale,
            format!(
                "Tailscale is {state} and this node is not logged in: run `tailscale up` on this machine, which is \
                 what serves the control origin (spec item 10 §6) and lets a phone reach it (item 11)"
            ),
        ),
        None => Finding::unknown(
            Check::Tailscale,
            "`tailscale status --json` printed something without a node state, so whether this machine is logged \
             in was not measured: run `tailscale status` by hand",
        ),
    }
}

/// The node state out of `tailscale status --json`, or `None` when the answer is not that shape.
///
/// JSON rather than the human text: the state is a field with a contract, and `tailscale status`'s prose is not
/// (ADR-0035's "a template asks for the field rather than parsing a sentence", applied to a status).
fn backend_state(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value.get("BackendState")?.as_str().map(str::to_string)
}

/// The listener `serve` binds: free before a start, or held by this machine's own server after one.
///
/// `serving` is `None` for `--quick` and `Some(health)` for `--full`; see [`run`] for why the moment decides what
/// "in use" means.
fn ports(config: &Config, serving: Option<bool>) -> Vec<Finding> {
    vec![port(config.control_listen, "control", serving)]
}

/// One listener's answer.
fn port(listen: SocketAddr, label: &str, serving: Option<bool>) -> Finding {
    if listen.port() == 0 {
        return Finding::pass(
            Check::Ports,
            format!(
                "{label} {listen} asks the kernel for a port, so there is nothing here to hold"
            ),
        );
    }
    match TcpListener::bind(listen) {
        Ok(listener) => {
            drop(listener);
            Finding::pass(Check::Ports, format!("{label} {listen} is free"))
        }
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => match serving {
            // Item 10 §7's moment: the deploy has just waited for `/api/health`, so an occupied port is the
            // machine serving rather than somebody else's process.
            Some(true) => Finding::pass(
                Check::Ports,
                format!(
                    "{label} {listen} is held by this machine's own `serve` (`GET /api/health` answers), which is \
                     what a serving machine looks like"
                ),
            ),
            _ => Finding::fail(
                Check::Ports,
                format!(
                    "{label} {listen} is in use ({error}): stop whatever holds it — `ss -ltnp` names the process — \
                     or move this listener to another port in the config file"
                ),
            ),
        },
        Err(error) => Finding::fail(
            Check::Ports,
            format!(
                "{label} {listen} cannot be bound ({error}): check that the address is this machine's and that \
                 the user may bind it, or change the listener in the config file"
            ),
        ),
    }
}

/// Whether `GET /api/health` answers 200 on `listen` — the one question that tells "this machine is serving"
/// from "something else holds the port".
///
/// Public because it has two callers and must answer both the same way: this module's port check, and `server
/// deploy`'s step 7, which waits on it before it calls a unit's start successful. A second copy of the
/// request would be a second meaning of "serving".
///
/// **A wrapper, not a request.** Since the request itself is [`crate::http::health::ask`], because
/// `holosmith status` reads the same payload for the same reason and two hand-written probes would be two
/// meanings of "this machine is answering".
pub fn health_answers(listen: SocketAddr) -> bool {
    crate::http::health::ask(listen).is_ok()
}

/// The database's schema against this binary's, read **without** migrating it (ADR-0047).
///
/// `serve` needs no restore after a rollback, so it warns on a database a newer release wrote and carries on;
/// `doctor` is the guard that runs before a start, so it refuses. A machine that has never served has no file and
/// that is a pass — a first boot is not a problem to fix.
fn database(config: &Config) -> Finding {
    let path = config.data_root.join(db::DATABASE_FILE);
    match db::recorded_without_migrating(&path) {
        Ok(None) => Finding::pass(
            Check::Database,
            format!(
                "there is no database at {} yet, and `serve` creates and migrates one at startup",
                path.display()
            ),
        ),
        Ok(Some(recorded)) => match schema::verdict(recorded, schema::SCHEMA_VERSION) {
            // The one sentence, from the one comparison: `serve` warns with this string and `doctor` refuses with
            // it (ADR-0047).
            Verdict::Newer => Finding::fail(
                Check::Database,
                Verdict::Newer.sentence(recorded, schema::SCHEMA_VERSION),
            ),
            verdict => Finding::pass(
                Check::Database,
                verdict.sentence(recorded, schema::SCHEMA_VERSION),
            ),
        },
        Err(error) => Finding::fail(
            Check::Database,
            format!(
                "the database at {} could not be read without migrating it ({error}): check that this user can \
                 read the data root, because `serve` cannot open it either",
                path.display()
            ),
        ),
    }
}

/// The release tree: what `current` resolves to, and whether the unit can execute through it (spec item 10).
///
/// One function with both arms, like every check here, and the arms are worth a table because the verdict is not "is
/// the tree tidy" but "can systemd start this machine":
///
/// | state | outcome |
/// | --- | --- |
/// | `current` resolves to `releases/<tag>/holosmith` | **pass**, naming the tag and the resolved path |
/// | it does not resolve, and the unit's `ExecStart` names this tree's `current/holosmith` | **fail** — systemd cannot exec what the link names |
/// | it does not resolve, and the unit runs something else | **pass** — a machine that has not promoted yet |
/// | it does not resolve, and there is no unit to read | **unknown** — no fact about what systemd would run |
///
/// The failure is a `--quick` failure on purpose: `--quick` is the unit's `ExecStartPre`, and a `current` the unit
/// executes through that resolves to nothing is the boot that pre-line exists to protect — it has already happened,
/// and the sentence names the hand fix. A machine whose unit names a plain binary is *not* that machine: `server
/// deploy` installs a binary and writes `ExecStart=` to it, and the first promotion is what points the unit through
/// `current`, so a broken link there is a tree nobody switched to rather than a machine that cannot start.
///
/// The two paths are [`Tools`]'s, not the machine's, for `perms`'s reason: a `--root` run reads its own install tree.
fn release_tree(root: &Path, unit_path: &Path) -> Finding {
    let tree = Release::at(root);
    let link = tree.link();
    let named = link.as_deref().and_then(|link| tree.tag_of(link));
    let unit = std::fs::read_to_string(unit_path);
    let exe = unit.as_deref().ok().and_then(release::unit_executable);
    let through = exe.as_ref() == Some(&tree.current().join(release::BINARY));

    // The pass every healthy machine answers: the link resolves, so say to what — the tag and the path, because the
    // tag is what a `version` inside it prints and the path is what `systemctl status` would show. The tuple is why
    // there is no `unwrap_or_default`: `live()` is `Some` only when the link named one of this tree's releases, so a
    // resolvable tree always has a tag to name.
    if let (Some(live), Some(tag)) = (tree.live(), named.clone()) {
        let resolved = std::fs::canonicalize(&live).unwrap_or(live);
        let sentence = match &exe {
            Some(exe) if through => format!(
                "{} -> releases/{tag}, and the unit's ExecStart runs {}: the release systemd starts is the one \
                 `current` names",
                tree.current().display(),
                resolved.display()
            ),
            Some(exe) => format!(
                "{} -> releases/{tag} ({}); the unit's ExecStart names {}, so a switch takes effect when the unit is \
                 written again",
                tree.current().display(),
                resolved.display(),
                exe.display()
            ),
            None => format!(
                "{} -> releases/{tag} ({})",
                tree.current().display(),
                resolved.display()
            ),
        };
        return Finding::pass(Check::Release, sentence);
    }

    // Everything below is a tree that does not resolve, so the sentence has to say which way it does not — and
    // whether `current` is a plain entry, because a *directory* named `current` is not replaced by `ln -sfn`.
    let entry = std::fs::symlink_metadata(tree.current());
    let plain = link.is_none() && entry.is_ok();
    let state = if link.is_none() {
        match &entry {
            Ok(meta) if !meta.file_type().is_symlink() => format!(
                "{} is a {} and not a symlink, and the layout is `releases/<tag>` with `current` a symlink",
                tree.current().display(),
                if meta.is_dir() { "directory" } else { "file" }
            ),
            _ => format!("{} does not exist", tree.current().display()),
        }
    } else {
        match &named {
            Some(tag) => format!(
                "{} names releases/{tag}, and {} is not there",
                tree.current().display(),
                tree.binary(tag).display()
            ),
            None => format!(
                "{} names {}, which is not one of this tree's releases (a link here is `releases/<tag>`)",
                tree.current().display(),
                link.as_deref()
                    .map(|link| link.display().to_string())
                    .unwrap_or_default()
            ),
        }
    };

    if through {
        // The remedy names a release that exists, so an operator can copy it out of the sentence; a plain entry has to
        // be removed first, because `ln -sfn` refuses a directory; and a tree with nothing to point at needs a deploy,
        // which is the only command that writes the unit and the binary.
        let fix = match tree.history().first() {
            Some(newest) if plain => format!(
                "Replace it — `rm -rf {} && ln -sfn releases/{newest} {}`",
                tree.current().display(),
                tree.current().display()
            ),
            Some(newest) => format!(
                "Point it at a release that exists — `ln -sfn releases/{newest} {}`",
                tree.current().display()
            ),
            None => "There is no release to point it at, so `scripts/deploy.sh` is what restores this machine's \
                     boot"
                .to_string(),
        };
        return Finding::fail(
            Check::Release,
            format!(
                "{state}, and the unit's ExecStart ({}) names it: systemd cannot start this machine. {fix}",
                tree.current().join(release::BINARY).display()
            ),
        );
    }
    match &exe {
        Some(exe) => Finding::pass(
            Check::Release,
            format!(
                "{state}; the unit's ExecStart names {}, so this machine does not execute through `current` — a \
                 promotion re-points it",
                exe.display()
            ),
        ),
        None => Finding::unknown(
            Check::Release,
            format!(
                "{state}, and {} names no `ExecStart=` ({}): there is no unit file to say what systemd would run, so \
                 nothing here can be called live — `scripts/deploy.sh` writes the unit and a promotion writes \
                 the tree",
                unit_path.display(),
                unit.as_ref()
                    .err()
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "no such key".to_string())
            ),
        ),
    }
}

/// The installed paths' modes and owners, against the one reference a machine has: its own data root's owner
/// (spec item 10 step 2's modes).
///
/// One check rather than one per path: a [`Finding`] is one check and one sentence, and a tree whose modes are
/// wrong is usually wrong in one way an operator fixes with one `chmod`. The reference is deliberately **not** a uid
/// from `getuid` and not any account's name — it is **the tree's own owner**, the data root's: every installed path
/// belonging to the same account as the data root is the invariant that holds on every machine, `--root` included,
/// without this module knowing which account that is.
///
/// The tree is the caller's, not the machine's: the config file and the admin directory come from [`Tools`], so a
/// `--root` deploy's `doctor --full` reads the tree it just wrote rather than the host's real install.
///
/// The limit is recorded rather than hidden: this asserts consistency and the modes the deploy writes, not "the
/// right account owns it" — there is no second account for it to be right about, because a machine is the
/// operator's own (ADR-0088), and the owner the deploy writes is whoever ran it.
fn perms(config: &Config, tools: &Tools) -> Finding {
    let data = &config.data_root;
    let owner = match std::fs::metadata(data) {
        Ok(metadata) => metadata.uid(),
        // A machine that has not deployed has no install tree, and that is not a wrong mode: it is the third
        // verdict, which is what keeps `doctor` runnable on a host that serves by hand.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Finding::unknown(
                Check::Perms,
                format!(
                    "{} is not there yet: a machine that has not run `scripts/deploy.sh` has no install tree to \
                     check",
                    data.display()
                ),
            );
        }
        Err(error) => {
            return Finding::fail(
                Check::Perms,
                format!(
                    "{} could not be read ({error}): the data root's owner is what every other installed path is \
                     compared with",
                    data.display()
                ),
            );
        }
    };
    let secrets = data.join(crate::key::SECRETS_DIR);
    let tree = [
        (data.clone(), 0o755),
        (secrets.clone(), 0o700),
        (secrets.join(crate::key::KEYS_FILE), 0o600),
        (tools.config_path.clone(), 0o644),
    ];
    let mut offenders = Vec::new();
    let mut absent = Vec::new();
    for (path, mode) in tree {
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                absent.push(format!("{} {mode:04o}", path.display()));
                continue;
            }
            Err(error) => {
                return Finding::fail(
                    Check::Perms,
                    format!(
                        "{} could not be read ({error}): its mode and its owner are what this check is for",
                        path.display()
                    ),
                );
            }
        };
        let found = metadata.permissions().mode() & 0o777;
        if found != mode {
            offenders.push(format!(
                "{} is {found:04o} where `scripts/deploy.sh` writes {mode:04o}: chmod {mode:04o} {}",
                path.display(),
                path.display()
            ));
        }
        if metadata.uid() != owner {
            offenders.push(format!(
                "{} is owned by {} where the tree's owner — the data root's — is {owner}: chown {owner}: {}",
                path.display(),
                metadata.uid(),
                path.display()
            ));
        }
    }
    if let Some(first) = offenders.first() {
        let mut sentence = first.clone();
        if offenders.len() > 1 {
            sentence.push_str(&format!("; also: {}", offenders[1..].join("; ")));
        }
        return Finding::fail(Check::Perms, sentence);
    }
    let mut sentence = format!(
        "the installed paths have the modes `scripts/deploy.sh` writes and belong to the data root's owner ({owner})"
    );
    if !absent.is_empty() {
        sentence.push_str(&format!("; not there yet: {}", absent.join(", ")));
    }
    Finding::pass(Check::Perms, sentence)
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

/// Whether one of the machine's proxies is up. Read, never started: `serve`'s boot owns them (ADR-0045/0048).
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
            "{name} is not running: the machine's `serve` starts it on every Docker boot (spec item 10 §4), so \
             restart the server — or `docker rm -f {name}` and let the next boot create it"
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
/// still carry a git tag or a digest that this binary did not build, which is why `holosmith image build
/// --product` compares the same four keys (ADR-0057).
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
                     --product`, or point `base_image` at an image that has pi"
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
                     --product` rebuilds it, or point `base_image` at another image",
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
                 with `holosmith image build --product` is the fix a label read that failed points at"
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
/// is the list `serve` refuses on and the unit's `ExecStartPre`. Nothing here can be a failure: a project with no
/// recipe runs the base image, which is supported, and a project whose recipe has not been built yet will be built
/// on its first session. The arms are [`project_image`]'s.
///
/// A projects root that does not exist has no projects, which is an empty list and not a failure — the first
/// `project add` makes the directory, and `commands::project`'s list reads it the same way. A directory whose name is
/// not one a create would take is not a project ([`crate::projects::name_is_valid`]), which is what keeps
/// `.worktrees` — the build's own directory inside the projects root — out of the report.
fn project_images(
    config: &Config,
    machine: &dyn Machine,
    docker_ok: bool,
    because: &str,
) -> Vec<Finding> {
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
        // needs an edit still starts `serve`, and the create is where the refusal belongs.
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
                Finding::unknown(Check::Tailscale, "no daemon"),
                Finding::information(Check::Project, "no compiler"),
            ],
        };
        let text = report.render();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "doctor: quick");
        assert_eq!(lines[1], "docker: pass: the daemon answers");
        assert_eq!(lines[2], "git: fail: git is old: upgrade git");
        assert_eq!(lines[3], "tailscale: unknown: no daemon");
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
        // ADR-0044's rule, as the exit code: "could not measure" is not a failure, or a machine with no
        // Tailscale could not run `doctor` at all.
        let report = Report {
            depth: Depth::Quick,
            findings: vec![
                Finding::pass(Check::Docker, "the daemon answers"),
                Finding::unknown(Check::Tailscale, "no daemon"),
            ],
        };
        assert!(!report.failed());
        assert_eq!(report.failures().count(), 0);
    }

    #[test]
    fn a_systemd_that_is_not_there_is_unknown_and_one_that_is_is_a_pass() {
        let dir =
            std::env::temp_dir().join(format!("holosmith-doctor-systemd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let missing = systemd(&dir);
        assert_eq!(missing.outcome, Outcome::Unknown);
        assert!(
            missing.sentence.contains("scripts/deploy.sh"),
            "{}",
            missing.sentence
        );
        std::fs::create_dir_all(&dir).expect("the scratch directory is creatable");
        let present = systemd(&dir);
        assert_eq!(present.outcome, Outcome::Pass);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tailscale_json_answer_is_read_as_its_node_state() {
        let running = r#"{"BackendState":"Running","Self":{"HostName":"h"}}"#;
        assert_eq!(backend_state(running).as_deref(), Some("Running"));
        assert_eq!(
            backend_state(r#"{"BackendState": "NeedsLogin"}"#).as_deref(),
            Some("NeedsLogin")
        );
        assert_eq!(backend_state("{}"), None);
        assert_eq!(backend_state("not json"), None);
    }

    #[test]
    fn a_free_port_is_a_pass_and_a_held_one_names_the_fix() {
        // A port the kernel gave us, held for the length of the test: the fail arm is the one `ExecStartPre`
        // cares about, and 0 is the vacuous arm this asserts is not.
        let held = TcpListener::bind("127.0.0.1:0").expect("a port is bindable");
        let listen = held.local_addr().expect("the bound address is known");
        let config = Config {
            control_listen: listen,
            ..Config::default()
        };
        let findings = ports(&config, None);
        assert_eq!(findings.len(), 1, "one listener is one finding");
        assert_eq!(findings[0].outcome, Outcome::Fail);
        assert!(
            findings[0].sentence.contains("in use"),
            "{}",
            findings[0].sentence
        );
        assert!(
            findings[0].sentence.contains("ss -ltnp"),
            "the failure names no way to find the holder: {}",
            findings[0].sentence
        );
        // Port 0 is "the kernel will give me one", which is not a port that can be held.
        let asking = Config {
            control_listen: SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)),
            ..Config::default()
        };
        let findings = ports(&asking, None);
        assert_eq!(findings[0].outcome, Outcome::Pass);
        assert!(findings[0].sentence.contains("nothing here to hold"));

        // The item 10 §7 moment: with this machine's own health answering, a port it holds is the pass — held
        // across both arms, because the only interesting question about a *held* port is who is holding it.
        assert_eq!(
            port(listen, "control", Some(true)).outcome,
            Outcome::Pass,
            "a serving machine's own port must not be a failure"
        );
        // …and a held port on a machine that is *not* serving is the failure, which is what makes the line above
        // meaningful.
        assert_eq!(port(listen, "control", Some(false)).outcome, Outcome::Fail);
        drop(held);
        // The last arm asks about a port **this test has just taken and released**, and it takes a fresh one rather
        // than `listen`: `port` binds and drops the address it is given, and a parallel test binding `:0` in that gap
        // can be handed the port we just freed — measured as `AddrInUse` in a gate run, which is a flake in
        // this test and not a fact about the machine.
        let probe = TcpListener::bind("127.0.0.1:0").expect("a port is bindable");
        let fresh = probe.local_addr().expect("the bound address is known");
        drop(probe);
        assert_eq!(
            port(fresh, "control", None).outcome,
            Outcome::Pass,
            "the port is free again, so the last check would be vacuous if it still failed"
        );
    }

    #[test]
    fn a_port_this_machine_cannot_bind_names_the_address_and_not_a_holder() {
        // TEST-NET-1 is not an address this machine has, so the error is not `AddrInUse` and the sentence must not
        // tell the operator to stop a process (there is none).
        let finding = port("192.0.2.1:9".parse().expect("an address"), "control", None);
        assert_eq!(finding.outcome, Outcome::Fail);
        assert!(
            finding.sentence.contains("cannot be bound"),
            "{}",
            finding.sentence
        );
        assert!(
            !finding.sentence.contains("ss -ltnp"),
            "{}",
            finding.sentence
        );
    }

    #[test]
    fn a_tailscale_that_cannot_be_run_is_not_measured() {
        let missing = std::env::temp_dir().join(format!(
            "holosmith-no-such-tailscale-{}",
            std::process::id()
        ));
        let finding = tailscale(&missing);
        assert_eq!(finding.outcome, Outcome::Unknown);
        assert!(
            finding.sentence.contains("not runnable"),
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
    fn health_is_measured_and_not_assumed() {
        // A listener that answers `/api/health` with the payload, one that answers 200 with something else, and one
        // that answers nothing: the three answers the `--full` moment turns on.
        use std::net::TcpListener as Listener;
        // The payload's own shape (`Health`'s six keys); the reader takes the three it needs.
        let body = r#"{"name":"holosmith","version":"0.0.0","role":"server","uptime_s":0,"machine_name":"local","draining":false}"#;
        let answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let good = Listener::bind("127.0.0.1:0").expect("a port is bindable");
        let good_address = good.local_addr().expect("the address is known");
        let thread = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = good.accept() {
                let mut buffer = [0_u8; 512];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        assert!(health_answers(good_address));
        thread.join().expect("the answering thread finishes");

        // A 200 is not enough: a port another program holds must not read as this machine serving, or the deploy's
        // step 7 would call a unit's start successful over somebody else's server.
        let impostor = Listener::bind("127.0.0.1:0").expect("a port is bindable");
        let impostor_address = impostor.local_addr().expect("the address is known");
        let thread = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = impostor.accept() {
                let mut buffer = [0_u8; 512];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            }
        });
        assert!(
            !health_answers(impostor_address),
            "a 200 with no health payload is not this machine serving"
        );
        thread.join().expect("the answering thread finishes");

        let silent = Listener::bind("127.0.0.1:0").expect("a port is bindable");
        let silent_address = silent.local_addr().expect("the address is known");
        assert!(
            !health_answers(silent_address),
            "a listener that says nothing is not a serving machine"
        );
        drop(silent);
        assert!(
            !health_answers(silent_address),
            "a port nothing listens on is not a serving machine either"
        );
    }

    #[test]
    fn a_docker_dependent_check_without_a_daemon_is_not_a_verdict() {
        // Two different reasons, and the sentence must say the right one: a server whose daemon failed, and a hub
        // that is asked no Docker question at all (item 10 §6) — the second used to name a line the report does not
        // have.
        let failed = not_measured(
            "the isolation needs a container",
            "the docker check above failed",
        );
        assert!(failed.contains("docker check"), "{failed}");
        let hub = not_measured(
            "the isolation needs a container",
            "a hub runs no sessions, so item 10 §6 asks it no Docker question",
        );
        assert!(!hub.contains("above failed"), "{hub}");
        assert!(hub.contains("hub"), "{hub}");
        // The reason this matters: `serve` may run a `stub` backend on a machine with no daemon, and `doctor`
        // must still print its list rather than claiming a leak.
        let finding = network(
            &NoDaemon,
            &selftest::Names::of(&Config::default()),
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
            finding.sentence.contains("holosmith image build --product"),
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

    /// A hub is asked nothing about a tool key, and the proof is the store it did not read: an unreadable one would
    /// be a **fail** on any other machine.
    #[test]
    fn a_hub_is_not_asked_about_a_tool_key_and_reads_no_store() {
        let dir =
            std::env::temp_dir().join(format!("holosmith-doctor-hub-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("secrets")).expect("the scratch store is creatable");
        std::fs::write(dir.join("secrets").join("keys.toml"), "[not-a-table]\n")
            .expect("the unreadable store is writable");
        let config = Config {
            role: Role::Hub,
            data_root: dir.clone(),
            ..Config::default()
        };
        let tool = key::tool("linear").expect("the table names linear");
        let finding = tool_key(&config, tool);
        assert_eq!(finding.outcome, Outcome::Unknown, "{}", finding.sentence);
        assert!(
            finding.sentence.contains("hub")
                && finding.sentence.contains("nothing on it spends a tool key"),
            "the sentence does not say why a hub is asked nothing: {}",
            finding.sentence
        );
        // The reason is this check's own. A borrowed one said a tool key needs a session to spend it — measured false
        // on a server with no session — and ended by naming a Docker question a `tool-key` line is not about.
        for borrowed in ["needs a session to spend it", "Docker"] {
            assert!(
                !finding.sentence.contains(borrowed),
                "the hub's line carries the container checks' reason ({borrowed}): {}",
                finding.sentence
            );
        }
        // The same store on a server is the failure arm, which is what makes the line above evidence of not reading
        // it rather than of a store that happens to be readable.
        let server = Config {
            role: Role::Server,
            ..config
        };
        let read = tool_key(&server, tool);
        assert_eq!(read.outcome, Outcome::Fail, "{}", read.sentence);
        assert!(
            read.sentence.contains("could not be read"),
            "{}",
            read.sentence
        );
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

    /// A hub is asked nothing about its Linear configuration either, and the proof is the store it did not read: a mode
    /// that is configured on a server would be a failure there.
    #[test]
    fn a_hub_is_not_asked_whether_its_linear_configuration_has_a_key() {
        let dir = std::env::temp_dir().join(format!(
            "holosmith-doctor-hub-linear-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("secrets")).expect("the scratch store is creatable");
        std::fs::write(dir.join("secrets").join("keys.toml"), "[not-a-table]\n")
            .expect("the unreadable store is writable");
        let config = Config {
            role: Role::Hub,
            data_root: dir.clone(),
            linear: crate::config::Linear {
                mcp: LinearMcp::Write,
            },
            ..Config::default()
        };
        let finding = linear(&config);
        assert_eq!(finding.outcome, Outcome::Unknown, "{}", finding.sentence);
        assert!(
            finding.sentence.contains("hub")
                && finding.sentence.contains("it configures none with Linear"),
            "the sentence does not say why a hub is asked nothing: {}",
            finding.sentence
        );
        assert!(
            !finding.sentence.contains("could not be read"),
            "a hub read the store anyway: {}",
            finding.sentence
        );
        // The same store and mode on a server reach the store, so the line above is evidence of not reading it.
        let server = Config {
            role: Role::Server,
            ..config
        };
        let read = linear(&server);
        assert_eq!(read.outcome, Outcome::Unknown, "{}", read.sentence);
        assert!(
            read.sentence.contains("could not be read"),
            "the server's line does not carry the store's own error: {}",
            read.sentence
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The deploy's reading, as a rule over findings: a hand-built report is the only way to measure it, because no
    /// fixture makes a real machine hold a port, a wrong mode and a broken `current` at once — and what is being
    /// measured is which finding refuses, not a machine.
    fn deploy_report(findings: Vec<Finding>) -> Deploy {
        Deploy {
            report: Report {
                depth: Depth::Quick,
                findings,
            },
            measured_disk: None,
        }
    }

    /// **The three repairs are remarks and every other failure refuses.** The deploy's whole divergence from
    /// `doctor --quick` is this one rule, and it is measured in both directions: a machine whose only failures are the
    /// three an install repairs can be installed onto, and a machine with any other failure cannot.
    #[test]
    fn a_deploy_refuses_every_failure_but_the_three_it_repairs() {
        let remark = |check: Check| Finding::fail(check, "a finding the install repairs later");
        let repaired = deploy_report(vec![
            Finding::pass(Check::Docker, "the daemon answers"),
            remark(Check::Ports),
            remark(Check::Perms),
            remark(Check::Release),
        ]);
        assert!(
            repaired.refused().is_none(),
            "a machine the install repairs was refused: {:?}",
            repaired.refused()
        );
        assert_eq!(
            repaired.remarks().count(),
            3,
            "the three repairs are not all remarks: {}",
            repaired.render()
        );
        assert_eq!(
            repaired.render().lines().last(),
            Some("doctor: deploy: remarks: ports, perms, release"),
            "the reading is not named under the report: {}",
            repaired.render()
        );
        // The other direction: a finding the install cannot repair refuses, and it refuses with its own sentence.
        let refused = deploy_report(vec![
            remark(Check::Ports),
            Finding::unknown(Check::Tailscale, "this machine has no Tailscale"),
            Finding::fail(Check::Git, "git is old: upgrade git"),
        ]);
        let blocking = refused.refused().expect("a git failure refuses a deploy");
        assert_eq!(blocking.check, Check::Git);
        assert_eq!(blocking.sentence, "git is old: upgrade git");
        // An `unknown` is nobody's refusal, which is ADR-0044's rule one caller further out.
        assert_eq!(
            refused
                .remarks()
                .map(|finding| finding.check)
                .collect::<Vec<Check>>(),
            [Check::Ports]
        );
        assert_eq!(
            refused.render().lines().last(),
            Some("doctor: deploy: remarks: ports")
        );
        // A report with no remark says nothing extra: the exit code and the tally are the whole answer.
        let clean = deploy_report(vec![Finding::pass(Check::Docker, "the daemon answers")]);
        assert_eq!(clean.render(), clean.report.render());
        assert!(clean.refused().is_none());
    }

    /// A `df` that answers a fixed free space, so the disk question can be measured on a data root that does not
    /// exist without depending on this machine's own filesystem.
    fn df_shim(dir: &std::path::Path, available_kb: u64) -> PathBuf {
        let path = dir.join("df");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nprintf 'Filesystem 1024-blocks Used Available Capacity Mounted on\\n\
                 /dev/mapper/root 1000000000 1 {available_kb} 1%% /\\n'\n"
            ),
        )
        .expect("the shim is writable");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("the shim is executable");
        path
    }

    /// The disk question, re-asked where the deploy's first run will land it: the data root does not exist yet, so
    /// the nearest ancestor that does is what is measured — and the path is handed to the caller, whose line says
    /// which filesystem it was.
    #[test]
    fn a_deploys_disk_question_is_asked_about_the_nearest_ancestor_that_exists() {
        let dir = std::env::temp_dir().join(format!(
            "holosmith-doctor-deploy-disk-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the scratch directory is creatable");
        // 1 MiB against the default floor, so the re-asked finding is a real verdict either way: what this measures
        // is that it was asked at all, and where.
        let config = Config {
            data_root: dir.join("data").join("root"),
            docker_host: Some(format!("unix://{}", dir.join("no-daemon.sock").display())),
            ..Config::default()
        };
        let tools = Tools {
            preflight: preflight::Tools {
                df: df_shim(&dir, 1024),
                ..preflight::Tools::default()
            },
            // None of the install tree's paths are the scratch tree, and the report's findings about them are not
            // this test's subject: only the disk one is.
            ..Tools::default()
        };
        let read = deploy(&config, &tools, &NoDaemon);
        assert_eq!(
            read.measured_disk.as_deref(),
            Some(dir.as_path()),
            "the disk question was not re-asked about the ancestor that exists: {}",
            read.render()
        );
        let disk = read
            .report
            .findings
            .iter()
            .find(|finding| finding.check == Check::Disk)
            .expect("the quick list has a disk finding");
        assert_ne!(
            disk.outcome,
            Outcome::Unknown,
            "the re-asked finding is still unmeasured: {}",
            disk.sentence
        );
        assert!(
            disk.sentence.contains("min_free_gb") && !disk.sentence.contains("does not exist"),
            "the re-asked sentence is not about the filesystem: {}",
            disk.sentence
        );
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
