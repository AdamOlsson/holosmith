//! The CLI's machine preflight: the daemon `_ping`, git and disk.
//!
//! The controller's broker-backed boot asks the broker instead of touching the Docker socket; the host CLI's
//! `doctor` and `status` keep their direct daemon check for now, because they run on the host that owns the socket.

use std::io::ErrorKind;
use std::time::Duration;

use crate::config::Config;

pub use holosmith_controller::preflight::{Check, Complaint, Finding, MIN_GIT, Outcome, Tools};

/// How long the daemon has to answer `/_ping` before it is "not reachable".
const PING_TIMEOUT: Duration = Duration::from_secs(3);

/// The default socket a rootful daemon listens on, used when `docker_host` is unset.
pub const DEFAULT_DOCKER_HOST: &str = "unix:///var/run/docker.sock";

pub fn check(config: &Config) -> Vec<Complaint> {
    check_with(config, &Tools::default())
}

pub fn check_with(config: &Config, tools: &Tools) -> Vec<Complaint> {
    report_with(config, tools)
        .iter()
        .filter_map(Complaint::of)
        .collect()
}

pub fn report_with(config: &Config, tools: &Tools) -> Vec<Finding> {
    let mut findings = vec![daemon(config)];
    findings.extend(holosmith_controller::preflight::report_without_daemon(
        config, tools,
    ));
    findings
}

pub fn daemon(config: &Config) -> Finding {
    docker(config.docker_host.as_deref())
}

fn docker(docker_host: Option<&str>) -> Finding {
    let host = docker_host.unwrap_or(DEFAULT_DOCKER_HOST);
    match host.split_once("://") {
        Some(("unix", path)) => match ping_unix(path) {
            Ok(()) => Finding::pass(
                Check::Docker,
                format!("the daemon at {host} answers `GET /_ping`"),
            ),
            Err(reason) => Finding::fail(Check::Docker, socket_sentence(host, path, &reason)),
        },
        Some(("tcp", authority)) => match ping_tcp(authority) {
            Ok(()) => Finding::pass(
                Check::Docker,
                format!("the daemon at {host} answers `GET /_ping`"),
            ),
            Err(reason) => Finding::fail(
                Check::Docker,
                format!(
                    "the docker daemon at {host} did not answer ({}): start it on that host, or set \
                     docker_host to a socket this machine can reach",
                    reason.message
                ),
            ),
        },
        Some(("ssh", _)) => Finding::fail(
            Check::Docker,
            format!(
                "{host} is an ssh host, which this build cannot check: run the daemon on this machine and set \
                 docker_host to a socket it can reach"
            ),
        ),
        _ => Finding::fail(
            Check::Docker,
            format!(
                "docker_host {host:?} is not a socket this build can use: write it as \
                 `unix:///var/run/docker.sock` or `tcp://host:port`"
            ),
        ),
    }
}

fn socket_sentence(host: &str, path: &str, reason: &Unreachable) -> String {
    if reason.kind == ErrorKind::PermissionDenied {
        return format!(
            "the docker socket {path} refused this account ({}): the socket is group-owned by the `docker` group, so \
             run `sudo usermod -aG docker <your account>` once and log out and back in — the group reaches a login \
             only at the next one — or set docker_host to a socket this account can open (a rootless daemon's is \
             `unix:///run/user/<uid>/docker.sock`)",
            reason.message
        );
    }
    format!(
        "the docker daemon at {host} did not answer ({}): start it with `sudo systemctl start docker`, or \
         set docker_host to the daemon you run",
        reason.message
    )
}

struct Unreachable {
    message: String,
    kind: ErrorKind,
}

impl Unreachable {
    fn of(error: std::io::Error) -> Self {
        Self {
            message: error.to_string(),
            kind: error.kind(),
        }
    }

    fn said(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: ErrorKind::Other,
        }
    }
}

fn ping_unix(path: &str) -> Result<(), Unreachable> {
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(path).map_err(Unreachable::of)?;
    stream
        .set_read_timeout(Some(PING_TIMEOUT))
        .map_err(Unreachable::of)?;
    stream
        .set_write_timeout(Some(PING_TIMEOUT))
        .map_err(Unreachable::of)?;
    ping(&mut stream)
}

fn ping_tcp(authority: &str) -> Result<(), Unreachable> {
    use std::net::{TcpStream, ToSocketAddrs};
    let address = authority
        .to_socket_addrs()
        .map_err(|error| Unreachable::said(format!("{authority} is not an address: {error}")))?
        .next()
        .ok_or_else(|| Unreachable::said(format!("{authority} is not an address")))?;
    let mut stream = TcpStream::connect_timeout(&address, PING_TIMEOUT)
        .map_err(|error| Unreachable::said(format!("{address}: {error}")))?;
    stream
        .set_read_timeout(Some(PING_TIMEOUT))
        .map_err(Unreachable::of)?;
    ping(&mut stream)
}

fn ping(stream: &mut (impl std::io::Read + std::io::Write)) -> Result<(), Unreachable> {
    stream
        .write_all(b"GET /_ping HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n")
        .map_err(Unreachable::of)?;
    let mut buffer = [0_u8; 1024];
    let read = stream.read(&mut buffer).map_err(Unreachable::of)?;
    let answer = String::from_utf8_lossy(&buffer[..read]);
    let mut parts = answer.splitn(2, "\r\n\r\n");
    let head = parts.next().unwrap_or_default();
    let body = parts.next().unwrap_or_default().trim();
    let status = head
        .lines()
        .next()
        .ok_or_else(|| Unreachable::said("the daemon closed the connection without answering"))?;
    if !status.contains(" 200") {
        return Err(Unreachable::said(format!("the daemon answered {status:?}")));
    }
    if !body.is_empty() && !body.eq_ignore_ascii_case("OK") {
        return Err(Unreachable::said(format!(
            "the daemon answered 200 with {body:?} instead of OK"
        )));
    }
    Ok(())
}
