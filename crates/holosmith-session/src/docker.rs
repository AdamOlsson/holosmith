//! The inner Docker daemon and the session identity it hands to the agent.
//!
//! `session-init` runs this module's [`InitHost`] adapter: a real Docker daemon is spawned as root inside the
//! session's user namespace, its Unix socket is made accessible to the host worktree uid, and the pty/agent command
//! is `exec`ed as that uid. Tests drive the same [`InitHost`] seam with an in-memory fake so the launch rules are
//! measured without a daemon.

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use holosmith_core::container::{
    BUILD_CACHE_ENV, PINNED_PROXY_ENV, apt_proxy_config_for, docker_proxy_config_for,
    dockerd_proxy_environment_for, npm_config_for, pinned_proxy_url,
};

/// The environment variable the mounted session helper is named in for the Docker CLI shim.
pub const HELPER_ENV: &str = "HOLOSMITH_SESSION_HELPER";
/// The environment variable carrying the uid the agent runs as.
pub const UID_ENV: &str = "HOLOSMITH_SESSION_UID";
/// The environment variable carrying the gid the agent runs as, when known.
pub const GID_ENV: &str = "HOLOSMITH_SESSION_GID";
/// The environment variable naming the worktree inside the session, for deriving the agent identity.
pub const WORKDIR_ENV: &str = "HOLOSMITH_SESSION_WORKDIR";
/// The environment variable overriding the dockerd program, for a test or a nonstandard image.
pub const DOCKERD_ENV: &str = "HOLOSMITH_SESSION_DOCKERD";
/// The environment variable overriding the inner Docker socket path.
pub const DOCKER_SOCKET_ENV: &str = "HOLOSMITH_SESSION_DOCKER_SOCKET";
/// The environment variable overriding the inner daemon's data root, for a test or another storage path.
pub const DOCKER_DATA_ROOT_ENV: &str = "HOLOSMITH_SESSION_DOCKER_DATA_ROOT";
/// The environment variable overriding the inner daemon's exec root.
pub const DOCKER_EXEC_ROOT_ENV: &str = "HOLOSMITH_SESSION_DOCKER_EXEC_ROOT";
/// The environment variable overriding the Docker CLI program the shim wraps.
pub const DOCKER_BIN_ENV: &str = "HOLOSMITH_DOCKER_BIN";
/// The environment variable overriding the directory `DOCKER_CONFIG` names inside a session.
pub const DOCKER_CONFIG_ENV: &str = "HOLOSMITH_SESSION_DOCKER_CONFIG";
/// The environment variable overriding the container build cache root inside a session.
pub const BUILD_CACHE_ROOT_ENV: &str = "HOLOSMITH_SESSION_BUILD_CACHE";
/// The environment variable overriding the filesystem root `session-init` writes config files under.
pub const CONFIG_ROOT_ENV: &str = "HOLOSMITH_SESSION_ROOT";

/// The daemon binary Docker Engine installs in the session image.
pub const DEFAULT_DOCKERD: &str = "/usr/bin/dockerd";
/// The inner daemon's socket, local to this session's container.
pub const DEFAULT_DOCKER_SOCKET: &str = "/var/run/docker.sock";
/// The inner daemon's data root; a session binds its host Docker storage here.
pub const DEFAULT_DOCKER_DATA_ROOT: &str = "/var/lib/docker";
/// The inner daemon's exec root.
pub const DEFAULT_DOCKER_EXEC_ROOT: &str = "/var/run/docker";
/// The Docker CLI the shim wraps.
pub const DEFAULT_DOCKER_BIN: &str = "/usr/bin/docker";
/// The directory `DOCKER_CONFIG` names inside a session by default.
pub const DEFAULT_DOCKER_CONFIG_DIR: &str = "/tmp/holosmith-docker-config";
/// The apt config path, relative to the config root, that points apt at the pinned proxy.
pub const APT_PROXY_FILE: &str = "etc/apt/apt.conf.d/99holosmith-pinned-proxy";
/// The global npm config path, relative to the config root, that points npm at the pinned proxy.
///
/// The node base image installs npm under `/usr/local`, so npm's own `globalconfig` is `/usr/local/etc/npmrc`
/// rather than `/etc/npmrc`; writing the path npm actually reads is what makes the setting take effect.
pub const NPM_CONFIG_FILE: &str = "usr/local/etc/npmrc";

/// The home directory Docker gives a container started as `uid`: the password entry's home, or `/` when the
/// image's `/etc/passwd` has no entry for that uid.
///
/// A standard session is started with `docker run --user <uid>:<gid>`, and Docker adds `HOME` from the image's
/// password database (falling back to `/` when there is no entry). A Sysbox session starts as root and drops to
/// that uid with `setpriv`, which leaves the root process's `HOME=/root` behind; this lookup gives the agent the
/// same `HOME` its standard launch would have, rather than another account's unreadable directory.
pub fn home_directory_for(uid: u32) -> PathBuf {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    home_from_passwd(&passwd, uid)
}

/// [`home_directory_for`] over the text of a passwd file, so the lookup is testable without the host's accounts.
pub fn home_from_passwd(passwd: &str, uid: u32) -> PathBuf {
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 6 && fields[2].parse::<u32>().ok() == Some(uid) {
            return if fields[5].is_empty() {
                PathBuf::from("/")
            } else {
                PathBuf::from(fields[5])
            };
        }
    }
    PathBuf::from("/")
}

/// Resolve a proxy URL whose host is a session-network alias to an address. A nested build container has no
/// resolver for the session's own Docker DNS, so the proxy is reached by address while the proxy itself resolves
/// the allow-listed upstream names. An address literal, an unparseable URL or a lookup miss keeps the value.
fn resolved_proxy_url(url: &str) -> String {
    use std::net::ToSocketAddrs;

    resolved_proxy_url_with(url, |host, port| {
        (host, port)
            .to_socket_addrs()
            .map(|found| found.collect())
            .unwrap_or_default()
    })
}

fn resolved_proxy_url_with(
    url: &str,
    lookup: impl FnOnce(&str, u16) -> Vec<std::net::SocketAddr>,
) -> String {
    use std::net::IpAddr;

    let Some(rest) = url.strip_prefix("http://") else {
        return url.to_string();
    };
    let (authority, path) = match rest.split_once('/') {
        Some((authority, tail)) => (authority, format!("/{tail}")),
        None => (rest, String::new()),
    };
    if authority.starts_with('[') {
        return url.to_string();
    }
    let Some((host, port_text)) = authority.rsplit_once(':') else {
        return url.to_string();
    };
    let Ok(port) = port_text.parse::<u16>() else {
        return url.to_string();
    };
    if host.parse::<IpAddr>().is_ok() {
        return url.to_string();
    }
    let addresses = lookup(host, port);
    let Some(address) = addresses
        .iter()
        .find(|address| address.is_ipv4())
        .or_else(|| addresses.first())
    else {
        return url.to_string();
    };
    match address.ip() {
        IpAddr::V4(ip) => format!("http://{ip}:{port}{path}"),
        IpAddr::V6(ip) => format!("http://[{ip}]:{port}{path}"),
    }
}

/// The session's pinned-source proxy URL: `HOLOSMITH_SESSION_PINNED_PROXY` when set and non-empty, otherwise
/// [`pinned_proxy_url`], with a hostname resolved to an address by [`resolved_proxy_url`].
pub(crate) fn session_pinned_proxy_url() -> String {
    let url = std::env::var(PINNED_PROXY_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(pinned_proxy_url);
    resolved_proxy_url(&url)
}

/// The uid and gid an agent process runs as inside a Sysbox session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionIdentity {
    pub uid: u32,
    pub gid: Option<u32>,
}

impl SessionIdentity {
    /// The value Docker's `--user` takes: `uid:gid` when the gid is known, otherwise the uid alone.
    pub fn user_value(&self) -> String {
        match self.gid {
            Some(gid) => format!("{}:{gid}", self.uid),
            None => self.uid.to_string(),
        }
    }

    /// Read `HOLOSMITH_SESSION_UID` and optional `HOLOSMITH_SESSION_GID`.
    pub fn from_environment() -> Option<Self> {
        let uid = std::env::var(UID_ENV).ok()?.trim().parse::<u32>().ok()?;
        let gid = std::env::var(GID_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok());
        Some(Self {
            uid,
            gid: Some(gid.unwrap_or(uid)),
        })
    }

    /// The owner of `workdir`, read from its metadata.
    pub fn of_workdir(workdir: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(workdir).ok()?;
        Some(Self {
            uid: metadata.uid(),
            gid: Some(metadata.gid()),
        })
    }

    /// This process's effective identity, used by the shim when no session environment is present.
    pub fn current() -> Option<Self> {
        let metadata = std::fs::metadata("/proc/self").ok()?;
        Some(Self {
            uid: metadata.uid(),
            gid: Some(metadata.gid()),
        })
    }

    /// Resolve the identity `session-init` must drop to: the explicit environment first, then the worktree owner.
    pub fn for_init(workdir: &Path) -> Result<Self, String> {
        if let Some(identity) = Self::from_environment() {
            return Ok(identity);
        }
        Self::of_workdir(workdir).ok_or_else(|| {
            format!(
                "cannot determine the agent uid from {}: mount the worktree there, or set {UID_ENV}",
                workdir.display()
            )
        })
    }

    /// Resolve the identity the shim defaults `--user` to: explicit session environment, worktree owner, then euid.
    pub fn for_shim(workdir: &Path) -> Result<Self, String> {
        if let Some(identity) = Self::from_environment() {
            return Ok(identity);
        }
        if let Some(identity) = Self::of_workdir(workdir) {
            return Ok(identity);
        }
        Self::current()
            .ok_or_else(|| "cannot determine the session uid for the Docker CLI shim".to_string())
    }
}

/// The dockerd invocation for one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerdSpec {
    pub program: PathBuf,
    pub socket: PathBuf,
    pub data_root: PathBuf,
    pub exec_root: PathBuf,
    pub pid_file: PathBuf,
    pub log: PathBuf,
    /// The pinned-source proxy URL the inner daemon, Docker CLI, apt and npm use.
    pub proxy_url: String,
    /// The root the apt and npm config files are written under (`/` inside a session).
    pub config_root: PathBuf,
    /// The Docker CLI config directory whose `config.json` carries the pinned proxy.
    pub docker_config_dir: PathBuf,
}

impl DockerdSpec {
    /// The daemon spec from the image's defaults or the test overrides in the environment.
    pub fn from_environment() -> Self {
        let program = std::env::var_os(DOCKERD_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DOCKERD));
        let socket = std::env::var_os(DOCKER_SOCKET_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DOCKER_SOCKET));
        let data_root = std::env::var_os(DOCKER_DATA_ROOT_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DOCKER_DATA_ROOT));
        let exec_root = std::env::var_os(DOCKER_EXEC_ROOT_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DOCKER_EXEC_ROOT));
        let pid_file = exec_root.join("docker.pid");
        let log = data_root.join("dockerd.log");
        let proxy_url = session_pinned_proxy_url();
        let config_root = std::env::var_os(CONFIG_ROOT_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let docker_config_dir = std::env::var_os(DOCKER_CONFIG_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DOCKER_CONFIG_DIR));
        Self {
            program,
            socket,
            data_root,
            exec_root,
            pid_file,
            log,
            proxy_url,
            config_root,
            docker_config_dir,
        }
    }

    /// The proxy environment the inner daemon carries, for the pinned proxy in force.
    pub fn proxy_environment(&self) -> Vec<(OsString, OsString)> {
        dockerd_proxy_environment_for(&self.proxy_url)
            .into_iter()
            .map(|(key, value)| (OsString::from(key), OsString::from(value)))
            .collect()
    }

    /// The apt config file session-init writes.
    pub fn apt_proxy_path(&self) -> PathBuf {
        self.config_root.join(APT_PROXY_FILE)
    }

    /// The npm config file session-init writes.
    pub fn npm_config_path(&self) -> PathBuf {
        self.config_root.join(NPM_CONFIG_FILE)
    }

    /// The Docker CLI config file session-init writes.
    pub fn docker_config_path(&self) -> PathBuf {
        self.docker_config_dir.join("config.json")
    }

    /// The three config files and their contents: apt, npm and the Docker CLI.
    pub fn config_files(&self) -> [(PathBuf, String); 3] {
        [
            (self.apt_proxy_path(), apt_proxy_config_for(&self.proxy_url)),
            (self.npm_config_path(), npm_config_for(&self.proxy_url)),
            (
                self.docker_config_path(),
                docker_proxy_config_for(&self.proxy_url),
            ),
        ]
    }

    /// The dockerd argv after the program name.
    pub fn arguments(&self) -> Vec<OsString> {
        vec![
            OsString::from("--host"),
            OsString::from(format!("unix://{}", self.socket.display())),
            OsString::from("--data-root"),
            self.data_root.clone().into_os_string(),
            OsString::from("--exec-root"),
            self.exec_root.clone().into_os_string(),
            OsString::from("--pidfile"),
            self.pid_file.clone().into_os_string(),
        ]
    }
}

/// One spawned inner daemon, as much as `session-init` needs to notice an early exit.
pub trait RunningDockerd {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;
    fn kill(&mut self) -> io::Result<()>;
}

impl RunningDockerd for std::process::Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        std::process::Child::try_wait(self)
    }

    fn kill(&mut self) -> io::Result<()> {
        std::process::Child::kill(self)
    }
}

/// The process and socket operations `session-init` performs, with a fake seam for tests.
pub trait InitHost {
    fn spawn_dockerd(&self, spec: &DockerdSpec) -> io::Result<Box<dyn RunningDockerd>>;
    fn socket_ready(&self, path: &Path) -> bool;
    fn make_socket_accessible(&self, path: &Path, identity: SessionIdentity) -> io::Result<()>;
    /// Write one config file `session-init` derives from the pinned proxy URL.
    fn write_config(&self, path: &Path, content: &str) -> io::Result<()>;
    /// Hand the Docker CLI's configuration directory to the session identity: the CLI writes its buildx state there
    /// after `session-init` has dropped privileges.
    fn own_docker_config_dir(&self, dir: &Path, identity: SessionIdentity) -> io::Result<()> {
        let _ = (dir, identity);
        Ok(())
    }
    /// Replace this process with `command`, as `identity`. On success this never returns; a fake returns `Ok(())`
    /// after recording the call.
    fn exec_command(
        &self,
        command: &[OsString],
        identity: SessionIdentity,
        environment: &[(OsString, OsString)],
    ) -> io::Result<()>;
}

/// The real host's processes and filesystem.
#[derive(Debug, Clone, Copy, Default)]
pub struct Host;

impl InitHost for Host {
    fn spawn_dockerd(&self, spec: &DockerdSpec) -> io::Result<Box<dyn RunningDockerd>> {
        std::fs::create_dir_all(&spec.data_root)?;
        std::fs::create_dir_all(&spec.exec_root)?;
        if let Some(parent) = spec.log.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&spec.log)?;
        let error_log = log.try_clone()?;
        let mut command = Command::new(&spec.program);
        command
            .args(spec.arguments())
            .envs(spec.proxy_environment())
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(error_log));
        let child = command.spawn()?;
        Ok(Box::new(child))
    }

    fn socket_ready(&self, path: &Path) -> bool {
        let metadata = match std::fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(_) => return false,
        };
        use std::os::unix::fs::FileTypeExt as _;
        if !metadata.file_type().is_socket() {
            return false;
        }
        UnixStream::connect(path).is_ok()
    }

    fn make_socket_accessible(&self, path: &Path, identity: SessionIdentity) -> io::Result<()> {
        std::os::unix::fs::chown(path, Some(identity.uid), identity.gid)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))
    }

    fn write_config(&self, path: &Path, content: &str) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
    }

    fn own_docker_config_dir(&self, dir: &Path, identity: SessionIdentity) -> io::Result<()> {
        use std::os::unix::fs::chown;
        chown(dir, Some(identity.uid), identity.gid)?;
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            chown(entry.path(), Some(identity.uid), identity.gid)?;
        }
        Ok(())
    }

    fn exec_command(
        &self,
        command: &[OsString],
        identity: SessionIdentity,
        environment: &[(OsString, OsString)],
    ) -> io::Result<()> {
        let program = command.first().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "there is no command to exec")
        })?;
        if !Path::new(program).is_absolute() && program.to_string_lossy().contains('/') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the command to exec has a relative path",
            ));
        }
        // A root-in-userns `session-init` has the root process's supplementary group 0 in its credentials. `setpriv`
        // is the safe, portable way to clear the supplementary list before changing uid/gid, because
        // `CommandExt::groups` is still unstable. A non-root invocation (a host test) is already the target identity
        // and cannot call `setgroups`, so it keeps the plain exec with the same uid/gid.
        let clear_groups =
            holosmith_core::identity::euid() == Some(holosmith_core::identity::ROOT_UID);
        let (program, arguments) = exec_invocation(command, identity, clear_groups);
        let mut child = Command::new(&program);
        child.args(&arguments);
        // `session-init` owns `HOLOSMITH_BUILD_CACHE`: an ambient value from the invoking process must not leak into
        // the session, and the only value a session sees is the one for a cache directory actually mounted here.
        child.env_remove(BUILD_CACHE_ENV);
        child.envs(environment.iter().map(|(key, value)| (key, value)));
        if !clear_groups {
            if let Some(gid) = identity.gid {
                child.gid(gid);
            }
            child.uid(identity.uid);
        }
        let error = child.exec();
        Err(error)
    }
}

/// The program and arguments `exec_command` runs: `setpriv --clear-groups --reuid … --regid … -- <command>` when
/// clearing the supplementary groups, otherwise the command itself with its uid/gid applied by the caller.
fn exec_invocation(
    command: &[OsString],
    identity: SessionIdentity,
    clear_groups: bool,
) -> (OsString, Vec<OsString>) {
    if !clear_groups {
        let program = command.first().cloned().unwrap_or_default();
        return (program, command.iter().skip(1).cloned().collect());
    }
    let mut arguments = vec![
        OsString::from("--clear-groups"),
        OsString::from("--reuid"),
        OsString::from(identity.uid.to_string()),
    ];
    if let Some(gid) = identity.gid {
        arguments.push(OsString::from("--regid"));
        arguments.push(OsString::from(gid.to_string()));
    }
    arguments.push(OsString::from("--"));
    arguments.extend(command.iter().cloned());
    (OsString::from("setpriv"), arguments)
}

/// One line of text from a program's stderr, for a failure sentence.
pub fn exit_status_sentence(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit status {code}"),
        (None, Some(signal)) => format!("signal {signal}"),
        (None, None) => "an unknown status".to_string(),
    }
}

/// The last bounded lines of `path`, for a failed daemon's sentence.
pub fn log_tail(path: &Path) -> String {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return String::new(),
    };
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(8)..].join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_identity_renders_the_user_argument() {
        let identity = SessionIdentity {
            uid: 1000,
            gid: Some(1000),
        };
        assert_eq!(identity.user_value(), "1000:1000");
        let uid_only = SessionIdentity {
            uid: 1000,
            gid: None,
        };
        assert_eq!(uid_only.user_value(), "1000");
    }

    #[test]
    fn a_named_proxy_resolves_to_an_ip_address_and_literals_are_unchanged() {
        assert_eq!(
            resolved_proxy_url("http://127.0.0.1:3129"),
            "http://127.0.0.1:3129"
        );
        assert_eq!(resolved_proxy_url("http://[::1]:3129"), "http://[::1]:3129");
        let resolved = resolved_proxy_url("http://localhost:3129");
        assert!(
            resolved.starts_with("http://127.0.0.1:3129")
                || resolved.starts_with("http://[::1]:3129"),
            "{resolved}"
        );
    }

    #[test]
    fn an_ipv6_only_resolution_is_bracketed() {
        let resolved = resolved_proxy_url_with("http://proxy.test:3129/prefix", |host, port| {
            assert_eq!(host, "proxy.test");
            assert_eq!(port, 3129);
            vec!["[::1]:3129".parse().expect("IPv6 socket address")]
        });
        assert_eq!(resolved, "http://[::1]:3129/prefix");
    }

    #[test]
    fn a_sessions_home_comes_from_the_target_uids_password_entry_or_root() {
        let passwd = "root:x:0:0:root:/root:/bin/sh\nnode:x:1000:1000::/home/node:/bin/bash\nempty:x:1001:1001:::/bin/sh\n";
        assert_eq!(home_from_passwd(passwd, 1000), PathBuf::from("/home/node"));
        assert_eq!(home_from_passwd(passwd, 1001), PathBuf::from("/"));
        assert_eq!(home_from_passwd(passwd, 60123), PathBuf::from("/"));
    }

    #[test]
    fn a_dockerd_spec_names_the_sessions_local_socket_and_storage() {
        let spec = DockerdSpec {
            program: PathBuf::from("/usr/bin/dockerd"),
            socket: PathBuf::from("/var/run/docker.sock"),
            data_root: PathBuf::from("/var/lib/docker"),
            exec_root: PathBuf::from("/var/run/docker"),
            pid_file: PathBuf::from("/var/run/docker/docker.pid"),
            log: PathBuf::from("/var/lib/docker/dockerd.log"),
            proxy_url: "http://pinned-proxy:3129".to_string(),
            config_root: PathBuf::from("/"),
            docker_config_dir: PathBuf::from("/tmp/holosmith-docker-config"),
        };
        let arguments: Vec<String> = spec
            .arguments()
            .into_iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            arguments,
            [
                "--host",
                "unix:///var/run/docker.sock",
                "--data-root",
                "/var/lib/docker",
                "--exec-root",
                "/var/run/docker",
                "--pidfile",
                "/var/run/docker/docker.pid",
            ]
        );
    }
    #[test]
    fn dropping_a_root_identity_clears_supplementary_groups_through_setpriv() {
        let command = vec![
            OsString::from("/usr/local/bin/holosmith"),
            OsString::from("pty"),
            OsString::from("--protocol"),
            OsString::from("1"),
        ];
        let identity = SessionIdentity {
            uid: 1000,
            gid: Some(1001),
        };
        let (program, arguments) = exec_invocation(&command, identity, true);
        assert_eq!(program, OsString::from("setpriv"));
        let rendered: Vec<String> = arguments
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            rendered,
            [
                "--clear-groups",
                "--reuid",
                "1000",
                "--regid",
                "1001",
                "--",
                "/usr/local/bin/holosmith",
                "pty",
                "--protocol",
                "1",
            ]
        );
        let (program, arguments) = exec_invocation(&command, identity, false);
        assert_eq!(program, command[0]);
        assert_eq!(arguments, command[1..]);
    }
}
