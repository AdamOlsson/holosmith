//! The `docker` CLI as a program: one place that runs it, one place that reads what it said.
//!
//! The backend does not speak the Docker HTTP API. Item 10 §1's `doctor` and the deploy steps are shell
//! commands against the same daemon, the mount and network flags are easier to get right as arguments than
//! as a JSON body, and a `docker` that answers is a fact an operator can reproduce by hand — which is what
//! makes a failure diagnosable from the row's `status_reason`. The price is a dependency on the CLI being
//! installed, and [`crate::preflight`] already refuses a Docker run when it is not.
//!
//! Everything here is **synchronous**, like [`crate::git::worktree`]: it runs one program and reads one answer,
//! and the backend calls it from `spawn_blocking` because the provisioner is a `tokio` task and a
//! subprocess in one blocks a worker for as long as Docker takes.
//!
//! `docker_host` is passed as `-H` rather than through the environment: the config key is where a rootless
//! socket or a TCP endpoint is written, the preflight reads the same value, and an inherited
//! `DOCKER_HOST` would be a second opinion about a machine the config already described.

use super::{ContainerState, Docker as DockerPort, DockerError as PortError, OneshotRun};
use std::fmt;
use std::path::PathBuf;
use std::process::Command;

/// How long a stopped container has before it is killed: spec item 6's `docker stop -t 10`.
pub const STOP_SECONDS: &str = "10";

/// The environment one `docker build` child gets to suppress BuildKit's default provenance attestation.
///
/// Docker's BuildKit export wraps every image in an attestation manifest whose digest moves on each cached rebuild,
/// even when the image config and layers are unchanged. The image store's `Id` is that index digest, so rebuilding an
/// unchanged base tag would give it a new `Id`; every project layer after `FROM holosmith-base:<version>` then misses
/// the layer cache. Suppressing the default attestation keeps a cached rebuild's identity stable, without changing
/// the image's config, labels or contents. The classic builder (`DOCKER_BUILDKIT=0`) ignores the variable.
const NO_DEFAULT_ATTESTATIONS: (&str, &str) = ("BUILDX_NO_DEFAULT_ATTESTATIONS", "1");

/// The `docker` command, pointed at the daemon `docker_host` names.
///
/// `None` leaves the choice to the CLI's own default (the rootful socket), which is what `docker_host`
/// being unset means everywhere else in this build.
#[derive(Debug, Clone)]
pub struct Docker {
    host: Option<String>,
    program: PathBuf,
}

impl Default for Docker {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Docker {
    pub fn new(host: Option<String>) -> Self {
        Self {
            host,
            program: PathBuf::from("docker"),
        }
    }

    /// One `docker` invocation, with `-H` when the config named a daemon.
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        if let Some(host) = &self.host {
            command.arg("-H").arg(host);
        }
        command
    }

    /// The `docker` invocation a captured build spawns: the host's command with default attestations suppressed.
    fn captured_command(&self, arguments: &[&str]) -> Command {
        let mut command = self.command();
        command
            .env(NO_DEFAULT_ATTESTATIONS.0, NO_DEFAULT_ATTESTATIONS.1)
            .args(arguments);
        command
    }

    /// One `docker` invocation as a value another module can spawn, with `-H` and the arguments set.
    ///
    /// For the one call in this build that is not "run it and read the answer": the agent's launch is
    /// attached, so its stdio belongs to the caller for as long as the container lives. Everything
    /// else here stays synchronous and hands back a string; this hands back the program — which is why there
    /// is no `run_container` beside `stop_container` any more.
    pub fn command_line(&self, arguments: &[String]) -> Command {
        let mut command = self.command();
        command.args(arguments);
        command
    }

    /// The same invocation as a line an operator can paste into a shell or a pipeline.
    ///
    /// `docker`, `-H` when the config named a daemon, then the arguments, each shell-quoted by [`quote`] so a path with
    /// a space in it stays one word. It is the verb's own output for `holosmith image run`: a pipeline
    /// that cannot have holosmith is handed the line instead, and a line that is not the one that ran is worse than
    /// no line at all — so this renders the same `-H` the spawn uses, from the same field.
    pub fn line(&self, arguments: &[String]) -> String {
        let mut words = vec!["docker".to_string()];
        if let Some(host) = &self.host {
            words.push("-H".to_string());
            words.push(host.clone());
        }
        words.extend(arguments.iter().cloned());
        words
            .iter()
            .map(|word| quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Run `docker <arguments>` and answer its stdout, or an error carrying the first line it printed.
    ///
    /// The first line rather than all of it: Docker puts the actionable sentence first and then repeats
    /// "Run 'docker run --help'", and a `status_reason` that reaches a phone is one sentence.
    pub fn run(&self, arguments: &[&str]) -> Result<String, DockerError> {
        let output = self.command().args(arguments).output().map_err(|error| {
            DockerError::new(
                arguments,
                format!("the docker command could not be run ({error})"),
            )
        })?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        Err(DockerError::new(
            arguments,
            first_line(
                &String::from_utf8_lossy(&output.stderr),
                output.status.code(),
            ),
        ))
    }

    /// Run `docker <arguments>` and answer whether it succeeded, discarding what it said.
    ///
    /// For the questions whose "no" is an ordinary answer — a container or a network that is not there.
    pub fn succeeds(&self, arguments: &[&str]) -> bool {
        self.command()
            .args(arguments)
            .output()
            .is_ok_and(|output| output.status.success())
    }

    /// Create the session's network: internal, so nothing on it can reach the internet or the host.
    ///
    /// Spec item 2: `docker network create --internal agents_<id>`. `--internal` is the whole point — a
    /// network without it has a gateway to the host and a route out — so it is not a flag a caller passes.
    pub fn create_internal_network(&self, name: &str) -> Result<(), DockerError> {
        self.ensure_network(name, true)
    }

    /// Create a network, reusing one that is already there.
    ///
    /// **An existing network is reused, not recreated**, whatever its flags: it is this session's from an
    /// earlier run (the teardown failed, or the process died). A network that exists with the wrong flags is a
    /// machine problem no `create` can fix, and `network create` would answer "already exists" — so asking first
    /// keeps the error for the case that matters, a daemon that cannot create networks at all. `internal` is the
    /// session-network flag, which is why it is a parameter and not two functions.
    pub fn ensure_network(&self, name: &str, internal: bool) -> Result<(), DockerError> {
        if self.succeeds(&["network", "inspect", name]) {
            return Ok(());
        }
        let mut arguments = vec!["network", "create"];
        if internal {
            arguments.push("--internal");
        }
        arguments.push(name);
        self.run(&arguments).map(|_| ())
    }

    /// The gateway address a network reports, when it has one.
    ///
    /// Only the network self-test asks, and only to learn *which* address the host is reachable on
    /// from a normal network. `None` for a network that does not exist, has no IPAM config (a driver that does
    /// not do IPAM) or reports Docker's `<no value>` for a missing field — three ways of saying "there is no
    /// address here to probe", and none of them is an error.
    ///
    /// **An internal network is not one of those cases**: it reports a gateway address like any other and
    /// simply has no route to it (measured, ADR-0044), which is why nothing here tries to tell internal from
    /// external by reading fields.
    pub fn gateway(&self, network: &str) -> Option<String> {
        let gateway = self
            .inspect(network, "{{(index .IPAM.Config 0).Gateway}}")
            .ok()?;
        if gateway.is_empty() || gateway == "<no value>" {
            return None;
        }
        Some(gateway)
    }

    /// Run `docker <arguments>` under a **bound**, answering `Ok(None)` when the bound expired and the child was
    /// killed.
    ///
    /// The one primitive every startup-path call needs: a daemon that accepts a request and then wedges must not
    /// hang the boot before the listener binds. It is a separate function from [`Docker::run`] because the two
    /// want different things from the same CLI — `run` waits forever and answers a string, and the callers here
    /// answer "it did not finish" rather than a sentence about what Docker said.
    fn bounded(
        &self,
        arguments: &[&str],
        bound: std::time::Duration,
    ) -> Result<Option<std::process::Output>, DockerError> {
        let mut child = self
            .command()
            .args(arguments)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| {
                DockerError::new(
                    arguments,
                    format!("the docker command could not be run ({error})"),
                )
            })?;
        let deadline = std::time::Instant::now() + bound;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(None);
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(error) => {
                    return Err(DockerError::new(
                        arguments,
                        format!("the docker command could not be waited on ({error})"),
                    ));
                }
            }
        }
        let output = child.wait_with_output().map_err(|error| {
            DockerError::new(
                arguments,
                format!("the docker command printed nothing readable ({error})"),
            )
        })?;
        Ok(Some(output))
    }

    /// Run a **detached** container under a bound, answering its container id.
    ///
    /// The companion container's start is the caller: `--detach` means the CLI returns as soon as the daemon has
    /// created the container, and the broker removes it when the companion or its session ends. It is **bounded**
    /// because it runs on a create's path — where a `docker run` can also have to pull the image first — and
    /// `Ok(None)` is "the start did not finish", not a verdict about the machine.
    pub fn run_detached(
        &self,
        arguments: &[String],
        bound: std::time::Duration,
    ) -> Result<Option<String>, DockerError> {
        let borrowed: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let Some(output) = self.bounded(&borrowed, bound)? else {
            return Ok(None);
        };
        if !output.status.success() {
            return Err(DockerError::new(
                &borrowed,
                first_line(
                    &String::from_utf8_lossy(&output.stderr),
                    output.status.code(),
                ),
            ));
        }
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ))
    }

    /// Remove a container by force under a bound, answering whether it happened — the startup path's spelling of
    /// [`Docker::remove_container`], and the same question (spec item 6's "ignore not-found").
    pub fn remove_container_bounded(&self, name: &str, bound: std::time::Duration) -> bool {
        self.removed_bounded(&["rm", "--force", name], bound)
    }

    /// Run `docker <arguments>` under a bound and answer the self-test's report: the probe's exit code and what it
    /// printed.
    ///
    /// The probe reports by **exit code**, so this is the one caller that reads the code rather than the text.
    /// `Ok(None)` is the bound expiring and the child being killed — "the probe did not finish", which is not a
    /// verdict about the machine.
    pub fn attempt(
        &self,
        arguments: &[String],
        bound: std::time::Duration,
    ) -> Result<Option<AttemptReport>, DockerError> {
        let borrowed: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let Some(output) = self.bounded(&borrowed, bound)? else {
            return Ok(None);
        };
        Ok(Some(AttemptReport {
            // A process killed by a signal has no code of its own; -1 is "not success and not a number Docker
            // gave us", which the self-test reads as a probe that did not finish.
            code: output.status.code().unwrap_or(-1),
            reached: String::from_utf8_lossy(&output.stdout).trim().to_string(),
            complaint: String::from_utf8_lossy(&output.stderr)
                .lines()
                .rev()
                .take(3)
                .collect::<Vec<&str>>()
                .into_iter()
                .rev()
                .collect::<Vec<&str>>()
                .join(" | "),
        }))
    }

    /// Remove a network, answering `false` when it was not there (which is not a failure: teardown of
    /// something a failed step never made must not block a delete, ADR-0023).
    pub fn remove_network(&self, name: &str) -> bool {
        self.succeeds(&["network", "rm", name])
    }

    /// Remove a network under a bound, answering whether it happened — the startup reconcile's spelling of
    /// [`Docker::remove_network`], for [`Docker::remove_container_bounded`]'s reason: it runs before
    /// the listener has an answer for anybody, so a wedged daemon may cost the bound and not the boot.
    pub fn remove_network_bounded(&self, name: &str, bound: std::time::Duration) -> bool {
        self.removed_bounded(&["network", "rm", name], bound)
    }

    /// One bounded removal: `Ok` and a zero exit is the only `true`, and a bound that expired is not a removal
    /// either. The primitive the two above are, so "did it happen" is one expression rather than two.
    fn removed_bounded(&self, arguments: &[&str], bound: std::time::Duration) -> bool {
        self.bounded(arguments, bound)
            .is_ok_and(|output| output.is_some_and(|output| output.status.success()))
    }

    /// Every container the daemon knows, by name, as the startup reconcile reads them (spec item 6).
    ///
    /// The filter is the spec's own (`docker ps -a --filter name=s_`), and it is **not** the rule that decides
    /// what is the build's: Docker's name filter is a substring match, so `name=s_` also answers a container
    /// called `my_s_things`. The naming convention is checked in Rust by the controller's reconcile pass, which is
    /// why this answers the daemon's answer and nothing more.
    pub fn container_names(
        &self,
        filter: &str,
        bound: std::time::Duration,
    ) -> Result<Vec<String>, DockerError> {
        let by_name = format!("name={filter}");
        self.names(
            &["ps", "-a", "--filter", &by_name, "--format", "{{.Names}}"],
            bound,
        )
    }

    /// Every network the daemon knows, by name, for the same reason as [`Docker::container_names`].
    pub fn network_names(
        &self,
        filter: &str,
        bound: std::time::Duration,
    ) -> Result<Vec<String>, DockerError> {
        let by_name = format!("name={filter}");
        self.names(
            &[
                "network",
                "ls",
                "--filter",
                &by_name,
                "--format",
                "{{.Name}}",
            ],
            bound,
        )
    }

    /// One listing under a bound: `--format` answers one name per line, so nothing Docker *says* is read
    /// (ADR-0035's rule — a template asks for the field rather than parsing a sentence).
    fn names(
        &self,
        arguments: &[&str],
        bound: std::time::Duration,
    ) -> Result<Vec<String>, DockerError> {
        let Some(output) = self.bounded(arguments, bound)? else {
            return Err(DockerError::new(
                arguments,
                format!("docker did not finish within {}s", bound.as_secs()),
            ));
        };
        if !output.status.success() {
            return Err(DockerError::new(
                arguments,
                first_line(
                    &String::from_utf8_lossy(&output.stderr),
                    output.status.code(),
                ),
            ));
        }
        Ok(listed_names(&String::from_utf8_lossy(&output.stdout)))
    }

    /// Join `container` to `network` under `alias`, replacing any connection it already had.
    ///
    /// The egress proxy is what a session's container can reach, and it reaches it by the **alias** rather
    /// than by the container's name: `docker network connect --alias` is what puts `egress-proxy` in the
    /// session network's DNS, and the proxy is joined to a network of its own as well, so the alias is the only
    /// spelling that means the same thing from both sides (spec item 2).
    ///
    /// **A disconnect first**, so this is idempotent without reading Docker's English: a second `connect`
    /// answers `endpoint with name … already exists in network`, and a resume runs this again over a network
    /// that survived an earlier stop. Forcing the disconnect first also re-applies the alias when it changed.
    pub fn join_network(
        &self,
        network: &str,
        container: &str,
        alias: &str,
    ) -> Result<(), DockerError> {
        let _ = self.succeeds(&["network", "disconnect", "--force", network, container]);
        self.run(&["network", "connect", "--alias", alias, network, container])
            .map(|_| ())
    }

    /// Detach `container` from `network`, answering `false` when it was not attached.
    ///
    /// Load-bearing rather than tidy: `docker network rm` refuses a network with an active endpoint, and a
    /// session's network has one for as long as the egress proxy is joined to it. ADR-0023's rule is
    /// that a delete leaves no `deleting` row, so the teardown leaves the network before it removes it.
    pub fn leave_network(&self, network: &str, container: &str) -> bool {
        self.succeeds(&["network", "disconnect", "--force", network, container])
    }

    /// Whether a container is *running* (not merely present), which is the question `doctor` asks about a proxy
    /// service.
    pub fn running(&self, name: &str) -> bool {
        self.inspect(name, "{{.State.Running}}")
            .is_ok_and(|running| running == "true")
    }

    /// Remove a container by force, answering `false` when it was not there (spec item 6's "ignore
    /// not-found", which uses before every start and the teardown uses after a failure).
    pub fn remove_container(&self, name: &str) -> bool {
        self.succeeds(&["rm", "--force", name])
    }

    /// Stop a running container, waiting spec item 6's ten seconds before it is killed.
    ///
    /// Answers `Ok(false)` when there was no container, which is an ordinary answer: a session that was never
    /// started, or one whose `--rm` container has already gone, is not a failure (ADR-0023's rule, applied to
    /// the stop policy). It answers `Err` when the daemon could not do it — a wedged daemon and a missing
    /// container are different facts, and a forced abort that leaves a container running must not be
    /// reported as a stop of a container that was never there. The existence check is what tells them apart
    /// without parsing Docker's English.
    ///
    /// The flag that says this stop was expected is written by the caller — `stop::Stopper`, before this
    /// call — because it is a row's column and a backend may not write one; the ten seconds are the
    /// spec's.
    pub fn stop_container(&self, name: &str) -> Result<bool, DockerError> {
        if !self.container_exists(name) {
            return Ok(false);
        }
        self.run(&["stop", "--time", STOP_SECONDS, name])
            .map(|_| true)
    }

    /// One `docker inspect` field, as Go's template syntax spells it — the seam the tests read flags
    /// through, and the only way to see what a running container's `HostConfig` really holds.
    pub fn inspect(&self, name: &str, format: &str) -> Result<String, DockerError> {
        self.run(&["inspect", "--format", format, name])
            .map(|text| text.trim().to_string())
    }

    /// Whether a container exists, running or not.
    pub fn container_exists(&self, name: &str) -> bool {
        self.succeeds(&["container", "inspect", name])
    }

    /// Whether an image is there, which is a question whose "no" is an ordinary answer.
    ///
    /// Asked before a label read and before a session's or companion's image check: an absent image is "not built
    /// yet", and only a daemon that cannot answer at all is an error. `container_exists`'s shape, one object over.
    pub fn image_exists(&self, image: &str) -> Result<bool, DockerError> {
        match self.run(&["image", "inspect", image]) {
            Ok(_) => Ok(true),
            Err(error) if not_found(&error.sentence) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// One `docker image inspect --format` field, as Go's template syntax spells it.
    ///
    /// `inspect` rather than `container inspect`, because the subject is an image: the labels a build wrote are
    /// `Config.Labels`, and reading them is how a deploy decides an image is current.
    pub fn image_inspect(&self, image: &str, format: &str) -> Result<String, DockerError> {
        self.run(&["image", "inspect", "--format", format, image])
            .map(|text| text.trim().to_string())
    }

    /// Run one `docker build` under a bound, answering its combined output.
    ///
    /// `input` is the context when the context is a tar on stdin, and `None` when the context is a directory the
    /// argument vector already names; `log` is where the output is kept, when somebody will read it.
    pub(crate) fn build_bounded(
        &self,
        arguments: &[String],
        input: Option<&[u8]>,
        log: Option<&std::path::Path>,
        bound: std::time::Duration,
    ) -> Result<Option<crate::images::Log>, DockerError> {
        self.run_captured(arguments, input, bound, log)
    }

    /// Run one `docker` child under a bound with its **output captured in a file** and, when it needs one, its input
    /// written to a pipe from a thread of its own.
    ///
    /// Three things make a build — an image build or a release build — unlike every other call here, and each is why
    /// this is not `run`:
    ///
    /// - **Its input may be a tar on a pipe.** The context is written by a **spawned thread**, so a daemon that
    ///   stops reading stdin cannot hold this call past its deadline: the poll below kills the child and the writer
    ///   dies on a closed pipe. A child that takes no input gets `/dev/null`, because a container that inherits
    ///   this process's stdin could consume a caller's pipe.
    /// - **Its output is hundreds or thousands of lines.** stdout and stderr go to a **file**, not to pipes: a pipe
    ///   nobody drains fills at 64 KiB and the build deadlocks, and a `Command::output` that buffered them would
    ///   hand back the same thing only after the build was over anyway. `log` names that file when it is one an
    ///   operator will read — a session's image build keeps `<data>/images/<repository>.log` — and `None` makes it
    ///   a scratch file in the temp directory that this call removes.
    /// - **A failed build is an answer, not an error.** So the status and the text come back together as a
    ///   [`crate::images::Log`], and `Ok(None)` means only "the build did not finish".
    pub(crate) fn run_captured(
        &self,
        arguments: &[String],
        input: Option<&[u8]>,
        bound: std::time::Duration,
        log: Option<&std::path::Path>,
    ) -> Result<Option<crate::images::Log>, DockerError> {
        let borrowed: Vec<&str> = arguments.iter().map(String::as_str).collect();
        // The scratch path is this call's to remove and a named log is not: `kept` is the one difference between
        // "nobody reads this" and "an operator is told to".
        let kept = log.is_some();
        let path = log.map_or_else(capture_path, std::path::Path::to_path_buf);
        if kept && let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                DockerError::new(
                    &borrowed,
                    format!(
                        "the build's log directory {} could not be made ({error}): a failed build's sentence \
                         names the log its whole output went to",
                        parent.display()
                    ),
                )
            })?;
        }
        let capture = std::fs::File::create(&path).map_err(|error| {
            DockerError::new(
                &borrowed,
                format!(
                    "the build's output could not be captured in {} ({error}): a build prints more than a \
                     pipe nobody drains can hold, so its output goes to a file this call reads back",
                    path.display()
                ),
            )
        })?;
        let stderr = capture.try_clone().map_err(|error| {
            DockerError::new(
                &borrowed,
                format!("the build's output file could not be shared ({error})"),
            )
        })?;
        let stdin = match input {
            Some(_) => std::process::Stdio::piped(),
            None => std::process::Stdio::null(),
        };
        let mut child = self
            .captured_command(&borrowed)
            .stdin(stdin)
            .stdout(std::process::Stdio::from(capture))
            .stderr(std::process::Stdio::from(stderr))
            .spawn()
            .map_err(|error| {
                DockerError::new(
                    &borrowed,
                    format!("the docker command could not be run ({error})"),
                )
            })?;
        let writer = match (input, child.stdin.take()) {
            (None, _) => None,
            (Some(_), None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(DockerError::new(
                    &borrowed,
                    "the build's stdin could not be written to, so no context was sent".to_string(),
                ));
            }
            (Some(context), Some(mut stdin)) => {
                // The writer is a thread of its own so that the deadline below runs whatever the daemon does with
                // the context: writing 40 MiB down a pipe the daemon never reads is a `write` that never returns.
                let context = context.to_vec();
                Some(std::thread::spawn(move || {
                    use std::io::Write as _;
                    let _ = stdin.write_all(&context);
                }))
            }
        };
        let deadline = std::time::Instant::now() + bound;
        let finished = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(error) => {
                    return Err(DockerError::new(
                        &borrowed,
                        format!("the docker command could not be waited on ({error})"),
                    ));
                }
            }
        };
        // The child is gone either way, so the writer's pipe is closed and this cannot block on it.
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        let text = std::fs::read(&path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        if !kept {
            let _ = std::fs::remove_file(&path);
        }
        let Some(status) = finished else {
            return Ok(None);
        };
        Ok(Some(crate::images::Log {
            success: status.success(),
            text,
        }))
    }

    /// Run one container to completion under a bound, capturing combined stdout/stderr in a temporary file.
    ///
    /// Same capture shape as [`Self::run_captured`]: a file rather than pipes so a chatty container cannot
    /// deadlock a reader, stdin `/dev/null`, polled with a deadline that kills the child. Unlike a build, a
    /// non-zero exit is an ordinary answer (`Some(OneshotRun)` with its code); `Ok(None)` is the bound expiring.
    pub fn oneshot_captured(
        &self,
        arguments: &[String],
        timeout: std::time::Duration,
    ) -> Result<Option<OneshotRun>, DockerError> {
        let borrowed: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let path = capture_path();
        let capture = std::fs::File::create(&path).map_err(|error| {
            DockerError::new(
                &borrowed,
                format!(
                    "the container's output could not be captured in {} ({error})",
                    path.display()
                ),
            )
        })?;
        let stderr = capture.try_clone().map_err(|error| {
            DockerError::new(
                &borrowed,
                format!("the container's output file could not be shared ({error})"),
            )
        })?;
        let mut child = self
            .command()
            .args(&borrowed)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(capture))
            .stderr(std::process::Stdio::from(stderr))
            .spawn()
            .map_err(|error| {
                let _ = std::fs::remove_file(&path);
                DockerError::new(
                    &borrowed,
                    format!("the docker command could not be run ({error})"),
                )
            })?;
        let deadline = std::time::Instant::now() + timeout;
        let finished = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&path);
                    return Err(DockerError::new(
                        &borrowed,
                        format!("the docker command could not be waited on ({error})"),
                    ));
                }
            }
        };
        let bytes = std::fs::read(&path).unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        let Some(status) = finished else {
            return Ok(None);
        };
        Ok(Some(OneshotRun {
            code: status.code().unwrap_or(-1),
            output: oneshot_tail(&bytes),
        }))
    }
}

/// The last bounded slice of a one-shot container's combined output, lossily decoded.
const ONESHOT_TAIL_BYTES: usize = 8 * 1024;

fn oneshot_tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(ONESHOT_TAIL_BYTES);
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

/// The `docker build` argument vector for one semantic request.
///
/// The request already carries the builder's policy — `--force-rm` for a classic build, and the local-cache flags
/// only when the build plan chose them — so this translates without reading the process environment. The context is
/// always last: `-` for an archive on stdin, or `-f recipe context` for a directory.
fn image_build_arguments(request: &super::BuildImageRequest) -> Vec<String> {
    let mut arguments = vec!["build".to_string(), "-t".to_string(), request.tag.clone()];
    if request.force_rm {
        arguments.push(crate::images::FORCE_RM.to_string());
    }
    for from in &request.cache_from {
        arguments.push("--cache-from".to_string());
        arguments.push(from.clone());
    }
    if let Some(to) = &request.cache_to {
        arguments.push("--cache-to".to_string());
        arguments.push(to.clone());
    }
    if request.no_cache {
        arguments.push("--no-cache".to_string());
    }
    for (key, value) in &request.build_args {
        arguments.push("--build-arg".to_string());
        arguments.push(format!("{key}={value}"));
    }
    match &request.source {
        super::BuildSource::Archive(_) => arguments.push("-".to_string()),
        super::BuildSource::Directory { recipe, context } => {
            arguments.push("-f".to_string());
            arguments.push(recipe.display().to_string());
            arguments.push(context.display().to_string());
        }
    }
    arguments
}

/// The names one `--format` listing printed: one per line, trimmed, empties dropped.
///
/// Split here rather than by each caller because a listing is the only place Docker answers a *list* of
/// things, and the newline that ends the last line is not a name.
fn listed_names(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// The first line of a tool's stderr, or a status-only sentence when it printed nothing.
fn first_line(stderr: &str, code: Option<i32>) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string);
    match (line, code) {
        (Some(line), _) => line,
        (None, Some(code)) => format!("docker exited {code} and printed nothing"),
        (None, None) => "docker was killed and printed nothing".to_string(),
    }
}

/// Whether Docker's first line is its "no such object" answer rather than a failure to answer.
///
/// The CLI exits non-zero for both an absent object and a daemon it could not reach, so the one distinction is
/// Docker's own `No such …` sentence; every other failure is a Docker error the caller must propagate.
fn not_found(sentence: &str) -> bool {
    sentence.contains("No such container")
        || sentence.contains("No such image")
        || sentence.contains("No such object")
}

/// A fresh path for one build's captured output, unique to this process and this run.
///
/// In the temp directory rather than beside the artifact: a build's output is hundreds of lines nobody keeps,
/// and the path is removed by the call that wrote it whatever the build did.
fn capture_path() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!(
        "holosmith-build-{}-{nanos}.log",
        std::process::id()
    ))
}

/// One bounded `docker` probe run's report: exit code, what it printed, and its last stderr lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptReport {
    pub code: i32,
    pub reached: String,
    pub complaint: String,
}

/// Why a `docker` invocation did not do what was asked, as one sentence for the row's `status_reason`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerError {
    /// What was asked, as Docker's own words: the leading arguments that are not flags, so
    /// `docker network create` and `docker run` read differently in a reason and neither carries a
    /// `--flag` that says nothing about the operation.
    operation: String,
    /// Docker's own first line, or ours when it printed none.
    sentence: String,
}

impl DockerError {
    fn new(arguments: &[&str], sentence: String) -> Self {
        Self {
            operation: arguments
                .iter()
                .take_while(|argument| !argument.starts_with('-'))
                .take(2)
                .copied()
                .collect::<Vec<&str>>()
                .join(" "),
            sentence,
        }
    }
}

impl fmt::Display for DockerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "docker {}: {}", self.operation, self.sentence)
    }
}

impl std::error::Error for DockerError {}

impl Docker {
    /// The host runtimes the daemon offers (`docker info`'s `.Runtimes` keys).
    pub fn runtimes(&self) -> Result<Vec<String>, DockerError> {
        const ARGUMENTS: [&str; 3] = ["info", "--format", "{{json .Runtimes}}"];
        let text = self.run(&ARGUMENTS)?;
        parse_runtime_table(&text).map_err(|sentence| DockerError::new(&ARGUMENTS, sentence))
    }

    /// Whether a device path is present on this host, where the daemon can see it.
    pub fn device_present(&self, path: &std::path::Path) -> bool {
        path.exists()
    }
}

/// Read `docker info --format '{{json .Runtimes}}'`'s answer as the host runtime names it lists.
fn parse_runtime_table(text: &str) -> Result<Vec<String>, String> {
    let value: serde_json::Value = serde_json::from_str(text.trim())
        .map_err(|error| format!("docker info did not answer a runtime table: {error}"))?;
    Ok(value
        .as_object()
        .map(|runtimes| runtimes.keys().cloned().collect())
        .unwrap_or_default())
}

/// Shell-quote one word, so a path an operator typed reaches a shell as **one argument** with its own text.
///
/// The line [`Docker::line`] prints is one an operator pastes into their own shell, so whatever is not quoted there is
/// re-parsed: `/srv/a b` becomes two words, `/srv/*` becomes whatever matched, and `;` becomes a second command. A word
/// made only of characters no shell acts on is returned unchanged — a plain path must read like a plain path — and
/// anything else is wrapped in single quotes with every `'` written as `'\''`, which is the one form POSIX `sh` reads
/// back byte for byte.
///
/// `~` is deliberately **not** in the safe set: unquoted, the shell would expand it, and this function promises the word
/// the caller wrote.
fn quote(text: &str) -> String {
    let safe = !text.is_empty()
        && text.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || matches!(
                    character,
                    '.' | '_' | '/' | '-' | '+' | ':' | '@' | '%' | '=' | ','
                )
        });
    if safe {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

// ---- the broker's semantic port ---------------------------------------------------------------

fn borrowed(arguments: &[String]) -> Vec<&str> {
    arguments.iter().map(String::as_str).collect()
}

fn port_error(operation: &'static str, error: DockerError) -> PortError {
    PortError::new(operation, error.to_string())
}

/// Ask a Docker daemon at `host` whether it answers `GET /_ping`.
///
/// The same small HTTP client `doctor` uses: a unix or TCP endpoint, a bounded connect and read, and an answer
/// that starts with an HTTP 200 line. An ssh endpoint is refused rather than reported as up.
fn ping_host(host: Option<&str>) -> Result<(), String> {
    use std::io::{Read as _, Write as _};
    use std::time::Duration;
    const TIMEOUT: Duration = Duration::from_secs(3);
    let host = host.unwrap_or("unix:///var/run/docker.sock");
    let mut stream: Box<dyn ReadWrite> = match host.split_once("://") {
        Some(("unix", path)) => {
            let stream =
                std::os::unix::net::UnixStream::connect(path).map_err(|error| error.to_string())?;
            stream
                .set_read_timeout(Some(TIMEOUT))
                .map_err(|error| error.to_string())?;
            stream
                .set_write_timeout(Some(TIMEOUT))
                .map_err(|error| error.to_string())?;
            Box::new(stream)
        }
        Some(("tcp", authority)) => {
            use std::net::ToSocketAddrs as _;
            let address = authority
                .to_socket_addrs()
                .map_err(|error| format!("{authority} is not an address: {error}"))?
                .next()
                .ok_or_else(|| format!("{authority} is not an address"))?;
            let stream = std::net::TcpStream::connect_timeout(&address, TIMEOUT)
                .map_err(|error| format!("{address}: {error}"))?;
            stream
                .set_read_timeout(Some(TIMEOUT))
                .map_err(|error| error.to_string())?;
            stream
                .set_write_timeout(Some(TIMEOUT))
                .map_err(|error| error.to_string())?;
            Box::new(stream)
        }
        Some(("ssh", _)) => {
            return Err(format!(
                "{host} is an ssh host, which this build cannot check: run the daemon on this machine and set \
                 docker_host to a socket it can reach"
            ));
        }
        _ => {
            return Err(format!(
                "docker_host {host:?} is not a socket this build can use: write it as \
                 `unix:///var/run/docker.sock` or `tcp://host:port`"
            ));
        }
    };
    stream
        .write_all(b"GET /_ping HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n")
        .map_err(|error| error.to_string())?;
    let mut buffer = [0_u8; 1024];
    let read = stream
        .read(&mut buffer)
        .map_err(|error| error.to_string())?;
    let answer = String::from_utf8_lossy(&buffer[..read]);
    let status = answer.lines().next().unwrap_or_default();
    if status.starts_with("HTTP/1.") && status.contains(" 200") {
        Ok(())
    } else if status.is_empty() {
        Err("the daemon closed the connection without answering".to_string())
    } else {
        Err(format!("the daemon answered {status:?}"))
    }
}

trait ReadWrite: std::io::Read + std::io::Write + Send {}
impl<T: std::io::Read + std::io::Write + Send> ReadWrite for T {}

impl DockerPort for Docker {
    fn ping(&self) -> Result<(), PortError> {
        ping_host(self.host.as_deref()).map_err(|error| PortError::new("ping", error))
    }

    fn create_container(&self, _name: &str, run_args: &[String]) -> Result<(), PortError> {
        let mut arguments = run_args.to_vec();
        if let Some(first) = arguments.first_mut()
            && first == "run"
        {
            *first = "create".to_string();
        }
        self.run(&borrowed(&arguments))
            .map(|_| ())
            .map_err(|error| port_error("create container", error))
    }

    fn start_container(&self, name: &str) -> Result<(), PortError> {
        self.run(&["start", name])
            .map(|_| ())
            .map_err(|error| port_error("start container", error))
    }

    fn remove_container(&self, name: &str) -> Result<bool, PortError> {
        if !self.succeeds(&["container", "inspect", name]) {
            return Ok(false);
        }
        self.run(&["rm", "--force", name])
            .map(|_| true)
            .map_err(|error| port_error("remove container", error))
    }

    fn stop_container(&self, name: &str) -> Result<bool, PortError> {
        Docker::stop_container(self, name).map_err(|error| port_error("stop container", error))
    }

    fn container_state(&self, name: &str) -> Result<ContainerState, PortError> {
        let text = match self.run(&[
            "container",
            "inspect",
            "--format",
            "{{.State.Running}}",
            name,
        ]) {
            Ok(text) => text,
            Err(error) if not_found(&error.sentence) => return Ok(ContainerState::default()),
            Err(error) => return Err(port_error("inspect container", error)),
        };
        Ok(ContainerState {
            exists: true,
            running: text.trim() == "true",
        })
    }

    fn list_containers(&self, prefix: &str) -> Result<Vec<String>, PortError> {
        let by_name = format!("name={prefix}");
        let text = self
            .run(&["ps", "-a", "--filter", &by_name, "--format", "{{.Names}}"])
            .map_err(|error| port_error("list containers", error))?;
        Ok(listed_names(&text)
            .into_iter()
            .filter(|name| name.starts_with(prefix))
            .collect())
    }

    fn create_network(&self, name: &str, internal: bool) -> Result<(), PortError> {
        self.ensure_network(name, internal)
            .map_err(|error| port_error("create network", error))
    }

    fn remove_network(&self, name: &str) -> Result<bool, PortError> {
        if !self.succeeds(&["network", "inspect", name]) {
            return Ok(false);
        }
        self.run(&["network", "rm", name])
            .map(|_| true)
            .map_err(|error| port_error("remove network", error))
    }

    fn network_exists(&self, name: &str) -> Result<bool, PortError> {
        Ok(self.succeeds(&["network", "inspect", name]))
    }

    fn join_network(&self, network: &str, container: &str, alias: &str) -> Result<(), PortError> {
        Docker::join_network(self, network, container, alias)
            .map_err(|error| port_error("join network", error))
    }

    fn leave_network(&self, network: &str, container: &str) -> Result<bool, PortError> {
        if !self.succeeds(&["network", "inspect", network]) {
            return Ok(false);
        }
        let text = self
            .run(&[
                "network",
                "inspect",
                "--format",
                "{{json .Containers}}",
                network,
            ])
            .map_err(|error| port_error("leave network", error))?;
        let endpoints: Option<std::collections::BTreeMap<String, serde_json::Value>> =
            serde_json::from_str(text.trim()).map_err(|error| {
                PortError::new(
                    "leave network",
                    format!("the network's endpoints were not JSON ({error})"),
                )
            })?;
        let attached = endpoints.unwrap_or_default().values().any(|endpoint| {
            endpoint.get("Name").and_then(serde_json::Value::as_str) == Some(container)
        });
        if !attached {
            return Ok(false);
        }
        self.run(&["network", "disconnect", "--force", network, container])
            .map(|_| true)
            .map_err(|error| port_error("leave network", error))
    }

    fn list_networks(&self, prefix: &str) -> Result<Vec<String>, PortError> {
        let by_name = format!("name={prefix}");
        let arguments = vec![
            "network".to_string(),
            "ls".to_string(),
            "--filter".to_string(),
            by_name,
            "--format".to_string(),
            "{{.Name}}".to_string(),
        ];
        let text = self
            .run(&borrowed(&arguments))
            .map_err(|error| port_error("list networks", error))?;
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && line.starts_with(prefix))
            .map(str::to_string)
            .collect())
    }

    fn network_gateway(&self, name: &str) -> Result<Option<String>, PortError> {
        Ok(self.gateway(name))
    }

    fn image_exists(&self, image: &str) -> Result<bool, PortError> {
        Docker::image_exists(self, image).map_err(|error| port_error("inspect image", error))
    }

    fn image_labels(
        &self,
        image: &str,
    ) -> Result<Option<std::collections::BTreeMap<String, String>>, PortError> {
        if !Docker::image_exists(self, image).map_err(|error| port_error("inspect image", error))? {
            return Ok(None);
        }
        let text = self
            .image_inspect(image, "{{json .Config.Labels}}")
            .map_err(|error| port_error("inspect image", error))?;
        Ok(Some(
            serde_json::from_str::<Option<std::collections::BTreeMap<String, String>>>(text.trim())
                .ok()
                .flatten()
                .unwrap_or_default(),
        ))
    }

    fn image_arch(&self) -> Result<String, PortError> {
        self.run(&["version", "--format", "{{.Server.Arch}}"])
            .map(|text| text.trim().to_string())
            .map_err(|error| port_error("inspect daemon", error))
    }

    fn build_image(
        &self,
        request: &super::BuildImageRequest,
    ) -> Result<super::BuildImageAnswer, PortError> {
        let arguments = image_build_arguments(request);
        let input = match &request.source {
            super::BuildSource::Archive(bytes) => Some(bytes.as_slice()),
            super::BuildSource::Directory { .. } => None,
        };
        match self.run_captured(&arguments, input, request.timeout, request.log.as_deref()) {
            Ok(Some(log)) => Ok(super::BuildImageAnswer {
                success: log.success,
                text: log.text,
            }),
            Ok(None) => Err(PortError::new(
                "build image",
                format!(
                    "the build did not finish within {}s",
                    request.timeout.as_secs()
                ),
            )),
            Err(error) => Err(port_error("build image", error)),
        }
    }

    fn run_detached(
        &self,
        name: &str,
        arguments: &[String],
        timeout: std::time::Duration,
    ) -> Result<(), PortError> {
        match Docker::run_detached(self, arguments, timeout) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(PortError::new(
                "run container",
                format!(
                    "the container {name} did not start within {}s",
                    timeout.as_secs()
                ),
            )),
            Err(error) => Err(port_error("run container", error)),
        }
    }

    fn run_ephemeral(
        &self,
        arguments: &[String],
        timeout: std::time::Duration,
    ) -> Result<String, PortError> {
        let borrowed = borrowed(arguments);
        let Some(output) = self
            .bounded(&borrowed, timeout)
            .map_err(|error| port_error("run helper container", error))?
        else {
            return Err(PortError::new(
                "run helper container",
                format!(
                    "the helper container did not finish within {}s",
                    timeout.as_secs()
                ),
            ));
        };
        if !output.status.success() {
            return Err(PortError::new(
                "run helper container",
                first_line(
                    &String::from_utf8_lossy(&output.stderr),
                    output.status.code(),
                ),
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    fn run_oneshot(
        &self,
        arguments: &[String],
        timeout: std::time::Duration,
    ) -> Result<Option<OneshotRun>, PortError> {
        self.oneshot_captured(arguments, timeout)
            .map_err(|error| port_error("run container", error))
    }

    fn runtimes(&self) -> Result<Vec<String>, PortError> {
        Docker::runtimes(self).map_err(|error| port_error("inspect daemon", error))
    }

    fn device_present(&self, path: &std::path::Path) -> bool {
        Docker::device_present(self, path)
    }

    fn start_attached(&self, name: &str) -> Result<super::AttachedProcess, PortError> {
        use std::process::Stdio;
        let mut child = self
            .command()
            .args(["start", "-a", "-i", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                PortError::new(
                    "start attached",
                    format!("the docker command could not be run ({error})"),
                )
            })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            PortError::new("start attached", "the container process has no stdin")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            PortError::new("start attached", "the container process has no stdout")
        })?;
        let stderr = child.stderr.take().ok_or_else(|| {
            PortError::new("start attached", "the container process has no stderr")
        })?;
        Ok(super::AttachedProcess {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            wait: Box::new(move || {
                let status = child
                    .wait()
                    .map_err(|error| PortError::new("wait attached", error.to_string()))?;
                Ok(status.code().unwrap_or(1))
            }),
        })
    }

    fn image_pi_version(&self, image: &str) -> Result<String, PortError> {
        let version = holosmith_core::pins::VERSION_ARGUMENT;
        self.run(&[
            "run",
            "--rm",
            "--network",
            "none",
            "--entrypoint",
            "pi",
            image,
            version,
        ])
        .map(|text| text.trim().to_string())
        .map_err(|error| port_error("probe image", error))
    }

    fn image_has_subagents(&self, image: &str) -> Result<bool, PortError> {
        Ok(self.succeeds(&[
            "run",
            "--rm",
            "--network",
            "none",
            "--entrypoint",
            "test",
            image,
            "-d",
            "/usr/local/lib/node_modules/pi-subagents",
        ]))
    }

    fn self_test_probe(
        &self,
        network: &str,
        image: &str,
        script: &str,
        targets: &[String],
        timeout: std::time::Duration,
    ) -> Result<Option<super::AttemptReport>, PortError> {
        let mut arguments = vec![
            "run".to_string(),
            "--rm".to_string(),
            "--network".to_string(),
            network.to_string(),
            image.to_string(),
            "node".to_string(),
            "-e".to_string(),
            script.to_string(),
        ];
        arguments.extend(targets.iter().cloned());
        self.attempt(&arguments, timeout)
            .map_err(|error| port_error("self-test probe", error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_names_the_operation_and_dockers_first_line() {
        let error = DockerError::new(
            &["network", "create", "--internal", "agents_x"],
            "Error response from daemon: could not find an available network".to_string(),
        );
        assert_eq!(
            error.to_string(),
            "docker network create: Error response from daemon: could not find an available network"
        );
        // A flag is not part of what was asked: `docker run --detach …` reads as `docker run`.
        let run = DockerError::new(
            &["run", "--detach", "--rm", "s_abc"],
            "no such image".into(),
        );
        assert_eq!(run.to_string(), "docker run: no such image");
    }

    #[test]
    fn a_listing_is_one_name_per_line_and_a_blank_line_is_not_one() {
        assert_eq!(
            listed_names("s_0123456789abcdef\nagents_0123456789abcdef\n\n  egress-proxy  \n"),
            vec![
                "s_0123456789abcdef".to_string(),
                "agents_0123456789abcdef".to_string(),
                "egress-proxy".to_string()
            ]
        );
        assert!(listed_names("").is_empty());
    }

    #[test]
    fn a_tool_that_printed_nothing_still_says_what_happened() {
        assert_eq!(
            first_line("", Some(1)),
            "docker exited 1 and printed nothing"
        );
        assert_eq!(
            first_line("\n\n  Error response from daemon: nope\nmore\n", Some(1)),
            "Error response from daemon: nope"
        );
        assert_eq!(
            first_line("   ", None),
            "docker was killed and printed nothing"
        );
    }

    #[test]
    fn the_line_is_the_spawn_the_host_and_the_quoting() {
        // `image run`'s own output (ADR-0130), so the two facts nothing else measures are here: the `-H` a config's
        // `docker_host` adds — the spawn's own field, not a second reading — and a word the shell would split.
        let arguments: Vec<String> = ["run", "-v", "/srv/a b:/work", "img", "sh -c"]
            .map(str::to_string)
            .to_vec();
        assert_eq!(
            Docker::new(None).line(&arguments),
            "docker run -v '/srv/a b:/work' img 'sh -c'"
        );
        assert_eq!(
            Docker::new(Some("unix:///run/user/1000/docker.sock".to_string())).line(&arguments),
            "docker -H unix:///run/user/1000/docker.sock run -v '/srv/a b:/work' img 'sh -c'"
        );
    }

    #[test]
    fn the_host_is_passed_as_a_flag_and_unset_means_the_clis_own_default() {
        // `-H` rather than `DOCKER_HOST`, because the config key is where a machine's daemon is written
        // and an inherited variable would be a second opinion about the same machine.
        let docker = Docker::new(Some("unix:///run/user/1000/docker.sock".to_string()));
        let command = docker.command();
        // A `Command` has no argument accessor, so the assertion is over what it prints: no host, no flag.
        let described = format!("{command:?}");
        assert!(described.contains("-H"), "{described}");
        assert!(
            described.contains("/run/user/1000/docker.sock"),
            "{described}"
        );
        let plain = format!("{:?}", Docker::new(None).command());
        assert!(!plain.contains("-H"), "{plain}");
    }

    #[test]
    fn a_build_suppresses_default_attestations() {
        let command = Docker::new(None).captured_command(&["build", "-t", "x", "-"]);
        let expected = Some(std::ffi::OsStr::new(NO_DEFAULT_ATTESTATIONS.1));
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == NO_DEFAULT_ATTESTATIONS.0 && value == expected),
            "the build command does not suppress default attestations"
        );
    }

    fn build_request(no_cache: bool) -> super::super::BuildImageRequest {
        super::super::BuildImageRequest {
            tag: "hs-demo:digest".to_string(),
            source: super::super::BuildSource::Archive(b"archive".to_vec()),
            build_args: vec![("KEY".to_string(), "value".to_string())],
            no_cache,
            force_rm: false,
            cache_from: if no_cache {
                Vec::new()
            } else {
                vec!["type=local,src=/cache/a".to_string()]
            },
            cache_to: Some("type=local,dest=/cache/b,mode=max".to_string()),
            log: None,
            timeout: std::time::Duration::from_secs(1),
        }
    }

    /// A classic-builder request is the shape the plan actually produces: `--force-rm` and no local-cache flags.
    fn classic_request() -> super::super::BuildImageRequest {
        super::super::BuildImageRequest {
            force_rm: true,
            cache_from: Vec::new(),
            cache_to: None,
            ..build_request(false)
        }
    }

    #[test]
    fn buildkit_emits_local_cache_flags_before_the_no_cache_and_context() {
        let arguments = image_build_arguments(&build_request(false));
        assert_eq!(arguments[0], "build");
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--cache-from", "type=local,src=/cache/a"]),
            "{arguments:?}"
        );
        assert!(
            arguments
                .windows(2)
                .any(|pair| { pair == ["--cache-to", "type=local,dest=/cache/b,mode=max"] }),
            "{arguments:?}"
        );
        assert_eq!(arguments.last().map(String::as_str), Some("-"));
        assert!(!arguments.iter().any(|word| word == "--force-rm"));
    }

    #[test]
    fn a_classic_request_keeps_force_rm_and_omits_local_cache_flags() {
        let arguments = image_build_arguments(&classic_request());
        assert!(arguments.iter().any(|word| word == "--force-rm"));
        assert!(!arguments.iter().any(|word| word.starts_with("--cache-")));
        assert_eq!(arguments.last().map(String::as_str), Some("-"));
    }

    #[test]
    fn a_forced_build_keeps_its_export_and_its_no_cache_flag() {
        let arguments = image_build_arguments(&build_request(true));
        assert!(arguments.iter().any(|word| word == "--no-cache"));
        assert!(
            arguments
                .iter()
                .any(|word| word == "type=local,dest=/cache/b,mode=max")
        );
        assert!(
            !arguments.iter().any(|word| word == "--cache-from"),
            "a forced build imported a cache: {arguments:?}"
        );
        assert_eq!(arguments.last().map(String::as_str), Some("-"));
    }

    /// Serialises the tests that write and exec a stub script: a fork in one can inherit the other's write
    /// descriptor for the moment before exec and make the second exec fail with ETXTBSY.
    static STUB_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct StubDocker {
        root: PathBuf,
        docker: Docker,
        _serial: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for StubDocker {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn stub_docker(label: &str, script: &str) -> StubDocker {
        let serial = STUB_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = std::env::temp_dir().join(format!(
            "holosmith-broker-docker-stub-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("stub directory");
        let program = root.join("docker");
        std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).expect("stub script");
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = std::fs::metadata(&program)
            .expect("stub metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&program, permissions).expect("stub permissions");
        StubDocker {
            root,
            docker: Docker {
                host: None,
                program,
            },
            _serial: serial,
        }
    }

    #[test]
    fn cleanup_port_calls_report_failed_removal_instead_of_absent_resources() {
        let stub = stub_docker(
            "cleanup",
            r#"case "$1 $2" in
  "container inspect")
    case "$3" in
      present|stuck) exit 0 ;;
      *) exit 1 ;;
    esac
    ;;
  "rm --force")
    case "$3" in
      present) exit 0 ;;
      stuck) echo "Error response from daemon: cannot remove" >&2; exit 1 ;;
      *) exit 1 ;;
    esac
    ;;
  "network inspect")
    if [ "$3" = "--format" ]; then
      case "$5" in
        attached) printf '%s\n' '{"id":{"Name":"key-proxy"}}' ;;
        unattached) printf '%s\n' '{}' ;;
        *) exit 1 ;;
      esac
      exit 0
    fi
    case "$3" in
      n-present|n-stuck|attached|unattached) exit 0 ;;
      *) exit 1 ;;
    esac
    ;;
  "network rm")
    case "$3" in
      n-present) exit 0 ;;
      n-stuck) echo "Error response from daemon: active endpoints" >&2; exit 1 ;;
      *) exit 1 ;;
    esac
    ;;
  "network disconnect")
    echo "Error response from daemon: disconnect failed" >&2
    exit 1
    ;;
  *) exit 1 ;;
esac"#,
        );
        let docker = &stub.docker;
        assert!(!DockerPort::remove_container(docker, "absent").expect("absent container"));
        assert!(DockerPort::remove_container(docker, "present").expect("removed container"));
        let error = DockerPort::remove_container(docker, "stuck").expect_err("failed removal");
        assert_eq!(error.operation, "remove container");

        assert!(!DockerPort::remove_network(docker, "n-absent").expect("absent network"));
        assert!(DockerPort::remove_network(docker, "n-present").expect("removed network"));
        let error = DockerPort::remove_network(docker, "n-stuck").expect_err("failed removal");
        assert_eq!(error.operation, "remove network");

        assert!(
            !DockerPort::leave_network(docker, "unattached", "key-proxy")
                .expect("unattached key-proxy")
        );
        let error = DockerPort::leave_network(docker, "attached", "key-proxy")
            .expect_err("failed disconnect");
        assert_eq!(error.operation, "leave network");
    }

    #[test]
    fn container_and_image_existence_distinguish_absent_from_a_daemon_failure() {
        let stub = stub_docker(
            "absent-vs-failed",
            r#"case "$1 $2" in
  "container inspect")
    case "$5" in
      present) printf '%s\n' true; exit 0 ;;
      stopped) printf '%s\n' false; exit 0 ;;
      absent) echo "Error response from daemon: No such container: absent" >&2; exit 1 ;;
      *) echo "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?" >&2; exit 1 ;;
    esac
    ;;
  "image inspect")
    case "$3" in
      present:tag) exit 0 ;;
      absent:tag) echo "Error response from daemon: No such image: absent:tag" >&2; exit 1 ;;
      *) echo "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?" >&2; exit 1 ;;
    esac
    ;;
  *) exit 1 ;;
esac"#,
        );
        let docker = &stub.docker;
        assert_eq!(
            DockerPort::container_state(docker, "present").expect("present container"),
            ContainerState {
                exists: true,
                running: true,
            }
        );
        assert_eq!(
            DockerPort::container_state(docker, "stopped").expect("stopped container"),
            ContainerState {
                exists: true,
                running: false,
            }
        );
        assert_eq!(
            DockerPort::container_state(docker, "absent").expect("absent container"),
            ContainerState::default()
        );
        let error = DockerPort::container_state(docker, "unreachable")
            .expect_err("daemon failure is not absence");
        assert_eq!(error.operation, "inspect container");
        assert!(error.sentence.contains("Cannot connect"), "{error}");

        assert!(DockerPort::image_exists(docker, "present:tag").expect("present image"));
        assert!(!DockerPort::image_exists(docker, "absent:tag").expect("absent image"));
        let error = DockerPort::image_exists(docker, "unreachable:tag")
            .expect_err("daemon failure is not a missing image");
        assert_eq!(error.operation, "inspect image");
        assert!(error.sentence.contains("Cannot connect"), "{error}");
    }
}
