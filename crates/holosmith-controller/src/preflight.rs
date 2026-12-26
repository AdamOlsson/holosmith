//! The preflight: what this machine must have before it can run a session (spec item 10 §1).
//!
//! The preflight checks run in two places — `holosmith doctor --quick` and the controller's startup — and that is
//! deliberate: a machine that fails one of them must fail *at startup*, not halfway through a turn, and the
//! sentence the operator reads must be the same one either way. This module is the list and the sentences; the
//! `doctor` is the command that prints them on demand, and the controller is the one that refuses.
//!
//! Three checks are answered here, because they are the three the controller refuses on. Everything else that
//! `doctor` asks — the merge trial, the database's schema, the proxies, the controller's health and the image's pi
//! version — lives in `doctor`, which assembles those three and the rest into one report.
//! The network self-test needs a container and lives in [`crate::selftest`]; it reports through the same
//! [`Complaint`] and refuses the same way, so a reader of one has read both (ADR-0044).
//!
//! **One check, one function, two arms.** A check answers a [`Finding`] — the check's word, whether it passed,
//! failed or could not be measured, and the sentence the operator reads — and [`Complaint`] is that finding's
//! *failing projection*. That is how `serve`'s refusal and `doctor`'s line keep **the same sentence string**:
//! there is one place per check that writes it, and no second table of pass-words that could drift (ADR-0028,
//! amended by ADR-0054).
//!
//! - **Docker** — the broker answers its `Ping`; the controller never opens the Docker socket itself.
//! - **Git** — `git --version` is 2.38 or newer, which is the release `git merge-tree --write-tree`
//!   arrived in (V2's mergeability check runs it).
//! - **Disk** — the data root's filesystem has `min_free_gb` free. Measured with `df -Pk` rather than
//!   `statvfs`: the crate's one `unsafe` module is the pty helper's, so a syscall here would be a second one, and
//!   a POSIX `df` is on every machine item 10 §1 describes (Linux with coreutils). A `df` that cannot be
//!   run is a complaint, not a pass — the same rule as `ssh://`.
//!
//! **Every failure is one sentence that names the fix**, and all of them are reported at once: a machine
//! missing two things should be fixable with two edits, not with two restarts (ADR-0006's rule for config,
//! applied to a machine).
//!
//! The whole thing is synchronous and dependency-free on purpose. It runs once, before the listener binds,
//! so an `async` task would buy nothing; `std`'s sockets and `Command` are what a startup question needs.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::Config;

/// The oldest git the merge check works with: `merge-tree --write-tree` first shipped in 2.38.
pub const MIN_GIT: (u64, u64) = (2, 38);

/// Which check spoke. It is the word before the sentence in every report, so an operator with two
/// complaints can tell which machine part each one is about.
///
/// **One table of words, for every check the build has** — not one here and another in `doctor`. A word is a
/// fact an operator greps (`docker`, `git`, …), so a second spelling of one would be a second way to be wrong;
/// the same reasoning `Check::Network` already carried. [`check`] answers [`Docker`](Self::Docker),
/// [`Git`](Self::Git) and [`Disk`](Self::Disk) in [`report_via_broker`]; [`crate::selftest`] answers
/// [`Network`](Self::Network);
/// `doctor` answers the rest and prints all of them beside these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Docker,
    Git,
    Disk,
    /// The machine's network isolation, measured by [`crate::selftest`] rather than by a command here.
    ///
    /// It is in this enum because it is reported the same way and refuses the same way, and because that story's
    /// `doctor` has to print it beside the other three. [`check`] never answers it: it needs a container, so it
    /// lives in its own module and `serve` adds its complaint to this list.
    Network,
    /// Whether the Docker Compose plugin is present, which the host Compose deployment needs.
    Compose,
    /// Whether the deployed controller answers its health endpoint.
    Controller,
    /// Whether git's `merge-tree --write-tree` behaves — V2's measurement, run by `doctor`.
    Merge,
    /// The database's schema against this binary's, read without writing it (ADR-0202).
    Database,
    /// Whether the machine's four session proxies `egress-proxy`/`key-proxy`/`mcp-proxy`/`pinned-proxy` are up.
    Proxy,
    /// Whether the configured agent image runs the pinned pi.
    Image,
    /// Whether `openssl` runs, which `holosmith proxy key` needs (ADR-0048, ADR-0071).
    ///
    /// It is in this enum because it is reported like every other machine question and only `doctor` asks it: no
    /// startup check runs it, because a machine whose `holosmith proxy key` cannot run must still boot (ADR-0071's D9).
    Openssl,
    /// Whether the key this machine stores for a tool still answers, one finding per [`crate::key::TOOLS`] row.
    ///
    /// Here for [`Openssl`](Self::Openssl)'s reason: only `doctor --full` asks it, and
    /// a word in a second table would be a second way for an operator's grep to miss it. It refuses no boot — a
    /// machine that has stored no key runs sessions that never call the tool, which is a machine `serve` must start
    /// (ADR-0101).
    ToolKey,
    /// Whether this machine's Linear configuration has a key to spend for the mode it names.
    ///
    /// A question of its own rather than a second [`ToolKey`](Self::ToolKey) sentence: `tool-key` asks whether the
    /// stored credential still answers, and this one asks whether the machine is configured to make a session call
    /// Linear at all — `[linear] mcp` says a session's agent is given the server, and a mode with no key stored answers
    /// every one of those calls `503` (ADR-0157). Here for the same reason: only `doctor --full` asks it, and a word in
    /// a second table would be a second way for an operator's grep to miss it.
    Linear,
    /// One project's session image: which tag its sessions run, and whether that image is built.
    ///
    /// One finding per project under the projects root, so a machine with three projects has three `project`
    /// lines and a machine with none has no line at all. Its word is not [`Image`](Self::Image)'s: that one is a
    /// verdict about the image `base_image` names, and this one is a fact about each project's own — neither a
    /// verdict nor, ever, a failure, because a project with no recipe runs the base image and one with an unbuilt
    /// recipe will be built on its first session ([`crate::projects::projectimage`], ADR-0123).
    Project,
    /// The sessions' record: how much disk `<data>/archive` holds.
    ///
    /// Not a verdict and never a failure, like [`Project`](Self::Project): a delete keeps ten records a project
    /// ([`crate::archive`]), and the one thing an operator needs from a corpus they cannot see is its size. Asked in
    /// **both** depths, because it is a fact about the data root rather than a question `serve` refuses on.
    Archive,
    /// A project's logical runtime request against the machine's `[runtimes]` catalogue and Docker's runtime list.
    Runtime,
    /// A project's logical device request against the machine's `[devices]` catalogue and the device filesystem.
    Device,
    /// Whether the operator-provided dictation model is readable, and whether the service's backend matches
    /// `[dictation] gpu`.
    Dictation,
    /// One configured host Pi resource directory from `[agent] skill_dirs`/`prompt_dirs`: visible under the
    /// data or projects root, or unchecked because an arbitrary host path is the daemon's to resolve (ADR-0215).
    Resource,
}

impl Check {
    /// The word the report prints.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Git => "git",
            Self::Disk => "disk",
            Self::Network => "network",
            Self::Compose => "compose",
            Self::Controller => "controller",
            Self::Merge => "merge",
            Self::Database => "database",
            Self::Proxy => "proxy",
            Self::Image => "image",
            Self::Openssl => "openssl",
            Self::ToolKey => "tool-key",
            Self::Linear => "linear",
            Self::Project => "project",
            Self::Archive => "archive",
            Self::Runtime => "runtime",
            Self::Device => "device",
            Self::Dictation => "dictation",
            Self::Resource => "resource",
        }
    }
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One thing this machine cannot do, as the operator has to read it: which check, and one sentence naming
/// the fix.
///
/// The sentence is *data* as well as text, because two readers print it: `serve`, which then refuses, and
/// the `doctor`, which prints the same words on demand. A backend carrying it would be a third
/// opinion about a machine the startup already refused, which is why it does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Complaint {
    pub check: Check,
    pub sentence: String,
}

impl Complaint {
    /// The failing projection of a finding, which is the only outcome `serve` refuses on.
    ///
    /// It is a projection rather than a second constructor table: a check writes its sentence **once**, and
    /// `doctor`'s line and this complaint carry the same string (ADR-0028, ADR-0054).
    pub fn of(finding: &Finding) -> Option<Self> {
        finding.is_failure().then(|| Self {
            check: finding.check,
            sentence: finding.sentence.clone(),
        })
    }
}

impl fmt::Display for Complaint {
    /// `docker: start it with …` — the check, then the sentence.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.check, self.sentence)
    }
}

/// What a check found, from the operator's side: the two verdicts, the one honest third, and the one that is not a
/// verdict at all.
///
/// Only [`Outcome::Fail`] is a reason not to run: an `unknown` is *"this check did not produce a verdict about
/// whether `serve` may run here"*, and its sentence says what was missing and what does need it. That is
/// ADR-0044's rule one level up — "we could not measure" is not "we measured a leak" — and it is what keeps
/// `doctor --quick` runnable in a deployed container whose checks cannot all produce a verdict (ADR-0054).
///
/// [`Outcome::Information`] is the fourth, and it is neither: nothing was measured and nothing failed. It is a fact
/// an operator is better off knowing — "this project's sessions have no compiler" — and it exists so that such a
/// fact can be printed without either claiming a verdict or being read as one (ADR-0123).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Unknown,
    Information,
}

impl Outcome {
    /// The word the report prints after the check.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Unknown => "unknown",
            Self::Information => "info",
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One check's answer: the check, its outcome, and the sentence the operator reads.
///
/// `serve` prints only the failing ones (as a [`Complaint`]); `doctor` prints all of them, which is what the
/// acceptance's "lists each check with pass/fail" is. The sentence is the same value in both, so the two
/// commands cannot disagree about a machine (ADR-0028).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub check: Check,
    pub outcome: Outcome,
    pub sentence: String,
}

impl Finding {
    pub fn pass(check: Check, sentence: impl Into<String>) -> Self {
        Self {
            check,
            outcome: Outcome::Pass,
            sentence: sentence.into(),
        }
    }

    pub fn fail(check: Check, sentence: impl Into<String>) -> Self {
        Self {
            check,
            outcome: Outcome::Fail,
            sentence: sentence.into(),
        }
    }

    pub fn unknown(check: Check, sentence: impl Into<String>) -> Self {
        Self {
            check,
            outcome: Outcome::Unknown,
            sentence: sentence.into(),
        }
    }

    /// A fact worth printing that is neither a verdict nor a failure (ADR-0123).
    pub fn information(check: Check, sentence: impl Into<String>) -> Self {
        Self {
            check,
            outcome: Outcome::Information,
            sentence: sentence.into(),
        }
    }

    pub fn is_failure(&self) -> bool {
        self.outcome == Outcome::Fail
    }
}

impl fmt::Display for Finding {
    /// `docker: pass: the broker … answers` — the check, the outcome, the sentence.
    ///
    /// Three colon-separated fields rather than padding, because a gate greps `^git: pass: ` and an operator
    /// reads the check first.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.check, self.outcome, self.sentence)
    }
}

/// The external programs this build runs under a test's control, as paths.
///
/// Three checks are a program's answer, and this is the seam that lets a test point them at a shim: the
/// production value is the name, which the machine's `PATH` resolves, and a test's is the shim it wrote. It is
/// a parameter rather than an environment variable because this crate denies `unsafe`, so `set_var` is not
/// reachable — and because an environment a second test could see is a flake waiting to happen.
///
/// `git` and `df` are the startup check's and `df` is the disk floor's, on both request paths
/// `du` is the per-session soft cap's watchdog, which is neither a request path nor a
/// startup check — so the value rides here because this is the one place a test can own a program. `openssl` is
/// the key proxy's certificate reader and the forwarding hop's TLS client, and it is here for the same reason.
#[derive(Debug, Clone)]
pub struct Tools {
    pub git: PathBuf,
    pub df: PathBuf,
    pub du: PathBuf,
    pub openssl: PathBuf,
}

impl Default for Tools {
    /// `git`, `df`, `du` and `openssl` from `PATH`, which is what the deployed containers carry.
    fn default() -> Self {
        Self {
            git: PathBuf::from("git"),
            df: PathBuf::from(crate::disk::DF),
            du: PathBuf::from(crate::session_host::quota::DU),
            openssl: PathBuf::from(crate::relay::OPENSSL),
        }
    }
}

/// The three startup checks against a controller whose container backend is the broker.
///
/// The daemon question is the broker's `ping`; the controller never opens the Docker socket itself.
pub fn check_via_broker(
    config: &Config,
    tools: &Tools,
    broker: &crate::broker_client::UnixBroker,
) -> Vec<Complaint> {
    report_via_broker(config, tools, broker)
        .iter()
        .filter_map(Complaint::of)
        .collect()
}

/// The report for a broker-backed boot: the broker's ping, git and disk.
pub fn report_via_broker(
    config: &Config,
    tools: &Tools,
    broker: &crate::broker_client::UnixBroker,
) -> Vec<Finding> {
    vec![
        broker_daemon(broker),
        git(&tools.git),
        disk(config, &tools.df),
    ]
}

fn broker_daemon(broker: &crate::broker_client::UnixBroker) -> Finding {
    use holosmith_core::broker_protocol::Operation;
    match broker.request_blocking(Operation::Ping) {
        Ok(holosmith_core::broker_protocol::Outcome::Pong) => Finding::pass(
            Check::Docker,
            format!(
                "the broker at {} answers and its daemon is reachable",
                broker.socket().display()
            ),
        ),
        Ok(other) => Finding::fail(
            Check::Docker,
            format!(
                "the broker at {} answered an unexpected reply ({other:?}): restart the broker service on this machine and check its docker_host",
                broker.socket().display()
            ),
        ),
        Err(error) if error.code() == "docker_unavailable" || error.code() == "docker_failed" => {
            Finding::fail(
                Check::Docker,
                format!(
                    "the broker at {} answers, but its Docker daemon is unreachable ({}): start the daemon with \
                     `sudo systemctl start docker`, or set docker_host to the daemon this machine runs",
                    broker.socket().display(),
                    error
                ),
            )
        }
        Err(error) => Finding::fail(
            Check::Docker,
            format!(
                "the broker at {} is not reachable ({}): start the broker service on this machine, or set the machine's data root so the controller finds its socket",
                broker.socket().display(),
                error
            ),
        ),
    }
}

/// The two checks that need no daemon: git and disk.
///
/// The CLI's doctor combines these with its own daemon question; the controller's broker-backed boot
/// uses them beside its broker ping.
pub fn report_without_daemon(config: &Config, tools: &Tools) -> Vec<Finding> {
    vec![git(&tools.git), disk(config, &tools.df)]
}

/// `git --version` at 2.38 or newer.
fn git(git: &Path) -> Finding {
    let output = match Command::new(git).arg("--version").output() {
        Ok(output) if output.status.success() => output,
        Ok(_) => {
            return Finding::fail(
                Check::Git,
                "git answered `git --version` with a failure: reinstall git 2.38 or newer",
            );
        }
        Err(error) => {
            return Finding::fail(
                Check::Git,
                format!(
                    "git is not runnable ({error}): install git 2.38 or newer, which is what \
                     `merge-tree --write-tree` needs"
                ),
            );
        }
    };
    let text = String::from_utf8_lossy(&output.stdout);
    match parse_git_version(&text) {
        Some(version) if version >= MIN_GIT => Finding::pass(
            Check::Git,
            format!(
                "git {}.{} is {}.{} or newer, which is where `merge-tree --write-tree` arrived",
                version.0, version.1, MIN_GIT.0, MIN_GIT.1
            ),
        ),
        Some((major, minor)) => Finding::fail(
            Check::Git,
            format!(
                "git is {major}.{minor} and holosmith needs {}.{} or newer for `merge-tree --write-tree`: \
                 upgrade git",
                MIN_GIT.0, MIN_GIT.1
            ),
        ),
        None => Finding::fail(
            Check::Git,
            format!(
                "`git --version` printed {text:?}, which is not a git version: reinstall git {}.{} or newer",
                MIN_GIT.0, MIN_GIT.1
            ),
        ),
    }
}

/// `(major, minor)` out of `git version 2.43.0`, or `None` for anything else.
fn parse_git_version(text: &str) -> Option<(u64, u64)> {
    let version = text.trim().strip_prefix("git version ")?;
    let mut parts = version.split(['.', '-', ' ']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// `min_free_gb` free on the data root's filesystem.
///
/// The measurement itself lives in [`crate::disk`], because two more readers want the same
/// number: the two request paths that start work. What stays here is this check's **sentences** — four for the
/// four ways the measurement can fail to happen, and the two that name the numbers — which are the boot's and
/// `doctor`'s, not a create's (ADR-0068).
///
/// **A data root that is not there yet is not a disk problem**, and that arm is why `doctor` and `serve` can agree
/// about a fresh machine: `serve` creates the directory before it asks (`commands/serve.rs`), so on `serve`'s path
/// there is always a filesystem to measure — while `doctor --quick` is item 10 §1, which an install runs before it
/// has created anything. `df` on a missing path is an error, so answering that error as *the disk is full*
/// would make a fresh host fail the check `serve` passes, and the sentence would name a fix that does not exist.
/// There is no filesystem to measure, so the outcome is `unknown` and the sentence says so (ADR-0054).
fn disk(config: &Config, df: &Path) -> Finding {
    let root = config.data_root.display();
    let available_gb = match crate::disk::measure(df, &config.data_root) {
        Ok(available_gb) => available_gb,
        Err(crate::disk::DiskError::Missing) => {
            return Finding::unknown(
                Check::Disk,
                format!(
                    "there is no data root at {root} yet, so there is no filesystem to measure and the controller \
                     creates one at startup: this is not a disk problem, and `min_free_gb` is checked from the \
                     first boot on"
                ),
            );
        }
        // `df` ran and refused: a data root that does not exist, or one under a directory this user cannot
        // traverse. Its own words are the fix's context, so they are in the sentence — "install coreutils"
        // would be advice about a program that just answered.
        Err(crate::disk::DiskError::Refused(said)) => {
            return Finding::fail(
                Check::Disk,
                format!(
                    "`df -Pk {root}` failed ({said}), so the free space `min_free_gb` guards could not be \
                     measured: check that the data root exists and that this user can reach it"
                ),
            );
        }
        Err(crate::disk::DiskError::Unrunnable(error)) => {
            return Finding::fail(
                Check::Disk,
                format!(
                    "df is not runnable ({error}), so the free space `min_free_gb` guards could not be \
                     measured: install coreutils"
                ),
            );
        }
        Err(crate::disk::DiskError::Unprintable(text)) => {
            return Finding::fail(
                Check::Disk,
                format!(
                    "`df -Pk {root}` printed {text:?}, which is not a POSIX df answer: install coreutils"
                ),
            );
        }
    };
    match crate::disk::verdict(available_gb, config.min_free_gb) {
        crate::disk::Verdict::Enough => Finding::pass(
            Check::Disk,
            format!(
                "{root} has {available_gb} GB free and min_free_gb is {}",
                config.min_free_gb
            ),
        ),
        crate::disk::Verdict::Short => Finding::fail(
            Check::Disk,
            format!(
                "{root} has {available_gb} GB free and min_free_gb is {}: free some space, or lower min_free_gb \
                 if this machine really has room for fewer sessions",
                config.min_free_gb
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finding_prints_its_check_its_outcome_and_its_sentence() {
        let finding = Finding::fail(Check::Git, "git is old: upgrade git");
        assert_eq!(finding.to_string(), "git: fail: git is old: upgrade git");
        let passed = Finding::pass(Check::Docker, "the daemon answers");
        assert_eq!(passed.to_string(), "docker: pass: the daemon answers");
        assert_eq!(Check::Docker.as_str(), "docker");
        assert_eq!(Check::Disk.to_string(), "disk");
        assert_eq!(Check::Dictation.as_str(), "dictation");
    }

    #[test]
    fn only_a_failure_becomes_the_complaint_serve_refuses_with() {
        // The rule ADR-0028 and ADR-0054 share: `serve` prints the same sentence `doctor` does, and an
        // `unknown` is not a reason to refuse a boot (ADR-0044).
        let failed = Finding::fail(Check::Git, "git is old: upgrade git");
        assert_eq!(
            Complaint::of(&failed),
            Some(Complaint {
                check: Check::Git,
                sentence: "git is old: upgrade git".to_string()
            })
        );
        assert_eq!(
            Complaint::of(&Finding::pass(Check::Git, "git is fine")),
            None
        );
        assert_eq!(
            Complaint::of(&Finding::unknown(Check::Controller, "no health answer")),
            None
        );
    }

    #[test]
    fn a_data_root_that_is_not_there_yet_is_not_a_disk_problem() {
        // `doctor --quick` is item 10 §1, which runs before an install creates anything, while `serve` creates the
        // directory before it asks. A `df` on the missing path is an error, and answering that as "the disk is
        // full" would make a fresh host fail the check `serve` passes (ADR-0054).
        let config = Config {
            data_root: std::env::temp_dir().join(format!(
                "holosmith-no-such-data-root-{}",
                std::process::id()
            )),
            ..Config::default()
        };
        let finding = disk(&config, Path::new("df-that-is-never-run"));
        assert_eq!(finding.outcome, Outcome::Unknown);
        assert!(
            finding.sentence.contains("controller"),
            "{}",
            finding.sentence
        );
        assert!(
            finding.sentence.contains("min_free_gb"),
            "{}",
            finding.sentence
        );
        assert!(!finding.sentence.contains("free some space"));
    }

    #[test]
    fn a_git_version_is_two_numbers_and_the_rest_is_ignored() {
        assert_eq!(parse_git_version("git version 2.43.0\n"), Some((2, 43)));
        assert_eq!(parse_git_version("git version 2.38.0.rc1"), Some((2, 38)));
        assert_eq!(
            parse_git_version("git version 2.39.3 (Apple Git-146)"),
            Some((2, 39))
        );
        // The version macOS' `/usr/bin/git` prints before the toolchain is installed.
        assert_eq!(
            parse_git_version("git version 2.20.1 (Apple Git-117)"),
            Some((2, 20))
        );
        assert_eq!(parse_git_version("git version 3"), None);
        assert_eq!(parse_git_version("svn, version 1.14"), None);
        assert_eq!(parse_git_version(""), None);
    }
}
