//! `session-init`: start the inner Docker daemon, then become the terminal helper as the host worktree uid.
//!
//! A Sysbox session starts as root inside its own user namespace so the inner daemon can run. This module owns the
//! short startup: spawn `dockerd`, wait for its Unix socket, give that socket to the agent's uid, and `exec` the
//! command after `--` with that uid and gid. The `exec` is deliberate: signals sent to the container's main process
//! and the command's exit status are the pty/agent's own, with no second process in the way.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use holosmith_core::container::{BUILD_CACHE_CONTAINER_ROOT, BUILD_CACHE_ENV, WORKDIR};

use crate::docker::{
    BUILD_CACHE_ROOT_ENV, DockerdSpec, GID_ENV, HELPER_ENV, Host, InitHost, SessionIdentity,
    UID_ENV, WORKDIR_ENV, exit_status_sentence, home_directory_for, log_tail,
};

/// How long the inner daemon has to create and answer its socket.
pub const SOCKET_TIMEOUT: Duration = Duration::from_secs(60);

/// How often the wait loop checks the socket and the daemon process.
const SOCKET_POLL: Duration = Duration::from_millis(25);

/// One `session-init` invocation after its environment has been resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitOptions {
    pub dockerd: DockerdSpec,
    pub identity: SessionIdentity,
    pub command: Vec<OsString>,
    pub helper: PathBuf,
    pub timeout: Duration,
    /// The mounted container build cache root, when either scope directory exists.
    pub build_cache: Option<PathBuf>,
}

impl InitOptions {
    /// Resolve the environment's paths, worktree identity and timeout for `command`.
    pub fn resolve(command: &[OsString]) -> Result<Self, String> {
        if command.is_empty() {
            return Err("there is no pty/pi command after `--`".to_string());
        }
        let workdir = std::env::var_os(WORKDIR_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(WORKDIR));
        let identity = SessionIdentity::for_init(&workdir)?;
        let dockerd = DockerdSpec::from_environment();
        let helper = std::env::current_exe()
            .ok()
            .map(|path| std::fs::canonicalize(&path).unwrap_or(path))
            .unwrap_or_else(|| PathBuf::from("holosmith-session"));
        let cache_root = cache_root_from(std::env::var_os(BUILD_CACHE_ROOT_ENV));
        let build_cache = existing_build_cache(&cache_root);
        Ok(Self {
            dockerd,
            identity,
            command: command.to_vec(),
            helper,
            timeout: SOCKET_TIMEOUT,
            build_cache,
        })
    }

    /// The environment additions the pty/pi process and its descendants see.
    pub fn child_environment(&self) -> Vec<(OsString, OsString)> {
        let mut environment = vec![
            (
                OsString::from("HOME"),
                home_directory_for(self.identity.uid).into_os_string(),
            ),
            (
                OsString::from(HELPER_ENV),
                self.helper.clone().into_os_string(),
            ),
            (
                OsString::from(UID_ENV),
                OsString::from(self.identity.uid.to_string()),
            ),
            (
                OsString::from("DOCKER_HOST"),
                OsString::from(format!("unix://{}", self.dockerd.socket.display())),
            ),
            (
                OsString::from("DOCKER_CONFIG"),
                self.dockerd.docker_config_dir.clone().into_os_string(),
            ),
            // Sessions default to BuildKit; the Docker CLI shim overrides the six proxy variables on the CLI
            // child with the resolved pinned-proxy environment. `DOCKER_BUILDKIT=0` remains the explicit
            // classic-builder fallback.
            (OsString::from("DOCKER_BUILDKIT"), OsString::from("1")),
        ];
        if let Some(gid) = self.identity.gid {
            environment.push((OsString::from(GID_ENV), OsString::from(gid.to_string())));
        }
        if let Some(root) = &self.build_cache {
            environment.push((
                OsString::from(BUILD_CACHE_ENV),
                root.clone().into_os_string(),
            ));
        }
        environment
    }
}

/// The cache root to inspect, treating an empty override as unset so it cannot become a relative path.
fn cache_root_from(override_value: Option<OsString>) -> PathBuf {
    override_value
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(BUILD_CACHE_CONTAINER_ROOT))
}

/// The cache root to export when at least one of its mounted scopes exists.
fn existing_build_cache(root: &Path) -> Option<PathBuf> {
    (root.join("base").is_dir() || root.join("project").is_dir()).then(|| root.to_path_buf())
}

/// `holosmith-session session-init -- <command...>`: run the startup and report a refusal if it cannot.
pub fn run(command: &[OsString]) -> ExitCode {
    let options = match InitOptions::resolve(command) {
        Ok(options) => options,
        Err(sentence) => {
            eprintln!("holosmith-session session-init: {sentence}");
            return ExitCode::FAILURE;
        }
    };
    run_with(&options, &Host)
}

/// Write the apt, npm and Docker CLI config files the inner daemon's builds read.
fn write_configs(
    spec: &DockerdSpec,
    identity: SessionIdentity,
    host: &dyn InitHost,
) -> Result<(), String> {
    for (path, content) in spec.config_files() {
        host.write_config(&path, &content).map_err(|error| {
            format!(
                "the pinned-proxy configuration {} could not be written: {error}",
                path.display()
            )
        })?;
    }
    host.own_docker_config_dir(&spec.docker_config_dir, identity)
        .map_err(|error| {
            format!(
                "the Docker CLI configuration directory {} could not be handed to uid {}: {error}",
                spec.docker_config_dir.display(),
                identity.uid
            )
        })?;
    Ok(())
}

/// Run one `session-init` over an adapter, so tests can fake the daemon and the `exec`.
pub fn run_with(options: &InitOptions, host: &dyn InitHost) -> ExitCode {
    if let Err(sentence) = write_configs(&options.dockerd, options.identity, host) {
        eprintln!("holosmith-session session-init: {sentence}");
        return ExitCode::FAILURE;
    }
    let mut dockerd = match host.spawn_dockerd(&options.dockerd) {
        Ok(child) => child,
        Err(error) => {
            eprintln!(
                "holosmith-session session-init: {} could not start: {error}",
                options.dockerd.program.display()
            );
            return ExitCode::FAILURE;
        }
    };
    let deadline = Instant::now() + options.timeout;
    loop {
        if host.socket_ready(&options.dockerd.socket) {
            break;
        }
        match dockerd.try_wait() {
            Ok(Some(status)) => {
                let tail = log_tail(&options.dockerd.log);
                if tail.is_empty() {
                    eprintln!(
                        "holosmith-session session-init: {} exited before {} appeared ({})",
                        options.dockerd.program.display(),
                        options.dockerd.socket.display(),
                        exit_status_sentence(status)
                    );
                } else {
                    eprintln!(
                        "holosmith-session session-init: {} exited before {} appeared ({}): {tail}",
                        options.dockerd.program.display(),
                        options.dockerd.socket.display(),
                        exit_status_sentence(status)
                    );
                }
                return ExitCode::FAILURE;
            }
            Ok(None) => {}
            Err(error) => {
                let _ = dockerd.kill();
                eprintln!(
                    "holosmith-session session-init: {} could not be waited for: {error}",
                    options.dockerd.program.display()
                );
                return ExitCode::FAILURE;
            }
        }
        if Instant::now() >= deadline {
            let _ = dockerd.kill();
            eprintln!(
                "holosmith-session session-init: {} did not appear within {} seconds",
                options.dockerd.socket.display(),
                options.timeout.as_secs()
            );
            return ExitCode::FAILURE;
        }
        std::thread::sleep(SOCKET_POLL);
    }
    if let Err(error) = host.make_socket_accessible(&options.dockerd.socket, options.identity) {
        let _ = dockerd.kill();
        eprintln!(
            "holosmith-session session-init: {} could not be made accessible to uid {}: {error}",
            options.dockerd.socket.display(),
            options.identity.uid
        );
        return ExitCode::FAILURE;
    }
    let environment = options.child_environment();
    match host.exec_command(&options.command, options.identity, &environment) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = dockerd.kill();
            eprintln!(
                "holosmith-session session-init: {} could not exec {}: {error}",
                options.dockerd.program.display(),
                Path::new(&options.command[0]).display()
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::ExitStatus;
    use std::sync::{Arc, Mutex};

    struct FakeDockerd {
        state: Arc<Mutex<FakeState>>,
    }

    #[derive(Default)]
    struct FakeState {
        exits_early: bool,
        socket_ready: bool,
        waited: bool,
        killed: bool,
    }

    impl crate::docker::RunningDockerd for FakeDockerd {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.waited = true;
            if state.exits_early {
                Ok(Some(ExitStatus::from_raw(1 << 8)))
            } else {
                Ok(None)
            }
        }

        fn kill(&mut self) -> io::Result<()> {
            self.state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .killed = true;
            Ok(())
        }
    }

    type Execution = (Vec<OsString>, SessionIdentity, Vec<(OsString, OsString)>);

    #[derive(Default)]
    struct FakeHost {
        state: Arc<Mutex<FakeState>>,
        written: Mutex<Vec<(PathBuf, String)>>,
        spawned: Mutex<Vec<DockerdSpec>>,
        accessible: Mutex<Vec<(PathBuf, SessionIdentity)>>,
        executed: Mutex<Vec<Execution>>,
    }

    impl InitHost for FakeHost {
        fn spawn_dockerd(
            &self,
            spec: &DockerdSpec,
        ) -> io::Result<Box<dyn crate::docker::RunningDockerd>> {
            self.spawned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(spec.clone());
            Ok(Box::new(FakeDockerd {
                state: Arc::clone(&self.state),
            }))
        }

        fn socket_ready(&self, _path: &Path) -> bool {
            self.state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .socket_ready
        }

        fn make_socket_accessible(&self, path: &Path, identity: SessionIdentity) -> io::Result<()> {
            self.accessible
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((path.to_path_buf(), identity));
            Ok(())
        }

        fn write_config(&self, path: &Path, content: &str) -> io::Result<()> {
            self.written
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((path.to_path_buf(), content.to_string()));
            Ok(())
        }

        fn exec_command(
            &self,
            command: &[OsString],
            identity: SessionIdentity,
            environment: &[(OsString, OsString)],
        ) -> io::Result<()> {
            self.executed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((command.to_vec(), identity, environment.to_vec()));
            Ok(())
        }
    }

    fn options() -> InitOptions {
        InitOptions {
            dockerd: DockerdSpec {
                program: PathBuf::from("/usr/bin/dockerd"),
                socket: PathBuf::from("/var/run/docker.sock"),
                data_root: PathBuf::from("/var/lib/docker"),
                exec_root: PathBuf::from("/var/run/docker"),
                pid_file: PathBuf::from("/var/run/docker/docker.pid"),
                log: PathBuf::from("/tmp/nonexistent-dockerd.log"),
                proxy_url: "http://pinned-proxy:3129".to_string(),
                config_root: PathBuf::from("/scratch"),
                docker_config_dir: PathBuf::from("/scratch/docker-config"),
            },
            identity: SessionIdentity {
                uid: 1000,
                gid: Some(1001),
            },
            command: vec![
                OsString::from("/usr/local/bin/holosmith"),
                OsString::from("pty"),
            ],
            helper: PathBuf::from("/usr/local/bin/holosmith"),
            timeout: Duration::from_millis(200),
            build_cache: None,
        }
    }

    #[test]
    fn a_session_exports_the_build_cache_only_when_a_directory_is_mounted() {
        let mut absent = options();
        assert!(
            !absent
                .child_environment()
                .contains(&(OsString::from(BUILD_CACHE_ENV), OsString::from(""))),
            "an absent cache exported an empty environment variable"
        );
        assert!(
            !absent
                .child_environment()
                .iter()
                .any(|(key, _)| key == BUILD_CACHE_ENV),
            "a session without a mounted cache exported {BUILD_CACHE_ENV}"
        );
        let root = PathBuf::from("/var/cache/holosmith/buildkit");
        absent.build_cache = Some(root.clone());
        assert!(
            absent
                .child_environment()
                .contains(&(OsString::from(BUILD_CACHE_ENV), root.into_os_string())),
            "a mounted cache did not reach the child environment"
        );
        let scratch =
            std::env::temp_dir().join(format!("holosmith-init-build-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        assert_eq!(existing_build_cache(&scratch), None);
        std::fs::create_dir_all(scratch.join("base")).expect("base scope");
        assert_eq!(existing_build_cache(&scratch), Some(scratch.clone()));
        let _ = std::fs::remove_dir_all(&scratch);
        assert_eq!(
            cache_root_from(Some(OsString::from(""))),
            PathBuf::from(BUILD_CACHE_CONTAINER_ROOT)
        );
        assert_eq!(
            cache_root_from(Some(OsString::from("/scratch/cache"))),
            PathBuf::from("/scratch/cache")
        );
        assert_eq!(
            cache_root_from(None),
            PathBuf::from(BUILD_CACHE_CONTAINER_ROOT)
        );
    }

    #[test]
    fn a_session_enables_buildkit() {
        let environment = options().child_environment();
        assert!(
            environment.contains(&(OsString::from("DOCKER_BUILDKIT"), OsString::from("1"))),
            "a session did not default to BuildKit: {environment:?}"
        );
        assert!(
            !environment.contains(&(OsString::from("DOCKER_BUILDKIT"), OsString::from("0"))),
            "a session selected the classic builder: {environment:?}"
        );
    }

    #[test]
    fn init_spawns_the_daemon_makes_the_socket_accessible_and_execs_as_the_worktree_uid() {
        let host = FakeHost::default();
        host.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .socket_ready = true;
        let options = options();
        assert_eq!(run_with(&options, &host), ExitCode::SUCCESS);
        let spawned = host
            .spawned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(spawned.as_slice(), std::slice::from_ref(&options.dockerd));
        let accessible = host
            .accessible
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            accessible.as_slice(),
            std::slice::from_ref(&(options.dockerd.socket.clone(), options.identity))
        );
        let executed = host
            .executed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(executed.len(), 1);
        assert_eq!(executed[0].0, options.command);
        assert_eq!(executed[0].1, options.identity);
        let env = &executed[0].2;
        assert!(env.contains(&(OsString::from(UID_ENV), OsString::from("1000"))));
        assert!(env.contains(&(OsString::from(GID_ENV), OsString::from("1001"))));
        assert!(env.contains(&(
            OsString::from("HOME"),
            home_directory_for(1000).into_os_string()
        )));
        assert!(env.contains(&(
            OsString::from(HELPER_ENV),
            OsString::from("/usr/local/bin/holosmith")
        )));
        assert!(env.contains(&(
            OsString::from("DOCKER_HOST"),
            OsString::from("unix:///var/run/docker.sock")
        )));
        assert!(env.contains(&(
            OsString::from("DOCKER_CONFIG"),
            OsString::from("/scratch/docker-config")
        )));
        let written = host
            .written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            written.len(),
            3,
            "apt, npm and Docker CLI config files: {written:?}"
        );
        assert!(written.iter().any(|(path, content)| {
            path == &PathBuf::from("/scratch/etc/apt/apt.conf.d/99holosmith-pinned-proxy")
                && content.contains("Acquire::http::Proxy \"http://pinned-proxy:3129\";")
        }));
        assert!(written.iter().any(|(path, content)| {
            path == &PathBuf::from("/scratch/usr/local/etc/npmrc")
                && content.contains("proxy=http://pinned-proxy:3129")
        }));
        assert!(written.iter().any(|(path, content)| {
            path == &PathBuf::from("/scratch/docker-config/config.json")
                && content.contains("\"httpProxy\":\"http://pinned-proxy:3129\"")
        }));
        assert!(
            spawned[0].proxy_environment().contains(&(
                OsString::from("HTTPS_PROXY"),
                OsString::from("http://pinned-proxy:3129")
            )),
            "the inner daemon has no pinned proxy in its environment"
        );
    }

    #[test]
    fn an_early_dockerd_exit_fails_without_execing_and_without_waiting_for_the_timeout() {
        let host = FakeHost::default();
        host.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .exits_early = true;
        let mut options = options();
        options.timeout = Duration::from_secs(5);
        let started = Instant::now();
        assert_eq!(run_with(&options, &host), ExitCode::FAILURE);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(
            host.executed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
        );
        assert!(
            !host
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .killed
        );
    }

    #[test]
    fn a_missing_socket_times_out_and_kills_the_daemon() {
        let host = FakeHost::default();
        let mut options = options();
        options.timeout = Duration::from_millis(60);
        assert_eq!(run_with(&options, &host), ExitCode::FAILURE);
        assert!(
            host.state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .killed
        );
        assert!(
            host.executed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
        );
    }

    #[test]
    fn a_missing_command_is_refused_before_a_daemon_starts() {
        assert_eq!(run(&[]), ExitCode::FAILURE);
        assert!(InitOptions::resolve(&[]).is_err());
    }
}
