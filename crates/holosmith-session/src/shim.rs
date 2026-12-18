//! The Docker CLI shim: default nested `run`/`create`/`exec` to the session's uid.
//!
//! Inside a Sysbox session the inner Docker daemon runs as root-in-userns, and a nested container started without
//! `--user` would run as root and write host worktree files owned by root. The session's `docker` command is this
//! shim around the image's real `/usr/bin/docker`; it injects `--user <session uid>` for `run`, `create` and `exec`
//! only when the caller did not name a user, and then `exec`s the real CLI so its stdin/stdout, exit status and
//! signals are unchanged. Every invocation overrides the six session proxy variables on the CLI child with the
//! session's resolved pinned-proxy environment, because BuildKit resolves registry metadata through the proxy
//! environment inherited by the CLI child; the agent's own shell environment is untouched.

use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use holosmith_core::container::{WORKDIR, dockerd_proxy_environment_for};

use crate::docker::{
    DEFAULT_DOCKER_BIN, DOCKER_BIN_ENV, SessionIdentity, WORKDIR_ENV, session_pinned_proxy_url,
};

/// The subcommand name the session helper accepts for the shim.
pub const SHIM_SUBCOMMAND: &str = "docker-shim";

/// Docker options that consume the following word when they do not use `=`.
///
/// One table for both scans below: `run`/`create`/`exec` options, their short spellings, and the global options
/// that may precede the action. It includes aliases Docker still accepts (`--net` for `--network`) and the
/// networking options (`--ip`, `--ip6`, `--link-local-ip`) whose value can otherwise be mistaken for the image.
const VALUE_OPTIONS: &[&str] = &[
    "-a",
    "--attach",
    "--add-host",
    "--annotation",
    "--blkio-weight",
    "--blkio-weight-device",
    "-c",
    "--cpu-shares",
    "--config",
    "--context",
    "-H",
    "--host",
    "--cap-add",
    "--cap-drop",
    "--cgroup-parent",
    "--cgroupns",
    "--cidfile",
    "--cpu-count",
    "--cpu-percent",
    "--cpu-period",
    "--cpu-quota",
    "--cpu-rt-period",
    "--cpu-rt-runtime",
    "--cpus",
    "--cpuset-cpus",
    "--cpuset-mems",
    "--detach-keys",
    "--device",
    "--device-cgroup-rule",
    "--device-read-bps",
    "--device-read-iops",
    "--device-write-bps",
    "--device-write-iops",
    "--dns",
    "--dns-option",
    "--dns-search",
    "--domainname",
    "-e",
    "--env",
    "--env-file",
    "--entrypoint",
    "--expose",
    "--gpus",
    "--group-add",
    "-h",
    "--hostname",
    "--health-cmd",
    "--health-interval",
    "--health-retries",
    "--health-start-interval",
    "--health-start-period",
    "--health-timeout",
    "--ip",
    "--ip6",
    "--ipc",
    "--isolation",
    "--kernel-memory",
    "-l",
    "--label",
    "--label-file",
    "--log-level",
    "--link",
    "--link-local-ip",
    "--log-driver",
    "--log-opt",
    "--mac-address",
    "-m",
    "--memory",
    "--memory-reservation",
    "--memory-swap",
    "--memory-swappiness",
    "--mount",
    "--name",
    "--net",
    "--network",
    "--network-alias",
    "--oom-score-adj",
    "--pid",
    "--pids-limit",
    "--platform",
    "-p",
    "--publish",
    "--pull",
    "--restart",
    "--runtime",
    "--security-opt",
    "--shm-size",
    "--stop-signal",
    "--stop-timeout",
    "--storage-opt",
    "--sysctl",
    "--tlscacert",
    "--tlscert",
    "--tlskey",
    "--tmpfs",
    "--ulimit",
    "--umask",
    "-u",
    "--user",
    "--userns",
    "--uts",
    "-v",
    "--volume",
    "--volume-driver",
    "--volumes-from",
    "-w",
    "--workdir",
];

fn takes_value(option: &str) -> bool {
    VALUE_OPTIONS.contains(&option)
}

fn is_user_option(token: &str) -> bool {
    token == "--user"
        || token == "-u"
        || token.starts_with("--user=")
        || (token.starts_with("-u") && token.len() > 2)
}

/// Rewrite a Docker CLI argv so `run`, `create` and `exec` carry `--user <value>` unless the caller already named
/// one. Global options before the subcommand and `docker container <action>` are understood.
pub fn rewrite_arguments(arguments: &[OsString], user: &str) -> Vec<OsString> {
    let words: Vec<String> = arguments
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let mut index = 0;
    while index < words.len() {
        let word = words[index].as_str();
        if word.starts_with('-') {
            if word.contains('=') {
                index += 1;
            } else if takes_value(word) {
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        break;
    }
    if index >= words.len() {
        return arguments.to_vec();
    }
    let mut action_index = index;
    let mut action = words[index].as_str();
    if action == "container" {
        let next = index + 1;
        if next >= words.len() {
            return arguments.to_vec();
        }
        action_index = next;
        action = words[next].as_str();
    }
    if !matches!(action, "run" | "create" | "exec") {
        return arguments.to_vec();
    }
    if has_user_option(&words, action_index + 1) {
        return arguments.to_vec();
    }
    let mut rewritten = Vec::with_capacity(arguments.len() + 2);
    rewritten.extend(arguments[..=action_index].iter().cloned());
    rewritten.push(OsString::from("--user"));
    rewritten.push(OsString::from(user));
    rewritten.extend(arguments[action_index + 1..].iter().cloned());
    rewritten
}

/// Whether [`has_user_option`]'s scan finds `--user`/`-u` among the action's own options.
///
/// The scan stops at the first non-option word after the action (the image for run/create, the container for exec):
/// a program argument after it is the container's command, not Docker's option.
fn has_user_option(words: &[String], start: usize) -> bool {
    let mut index = start;
    while index < words.len() {
        let word = words[index].as_str();
        if word == "--" {
            return false;
        }
        if is_user_option(word) {
            return true;
        }
        if word.starts_with('-') {
            if !word.contains('=') && takes_value(word) {
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        return false;
    }
    false
}

/// The real Docker CLI the shim wraps.
pub fn docker_binary() -> PathBuf {
    std::env::var_os(DOCKER_BIN_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DOCKER_BIN))
}

/// The worktree a session's shim derives its uid from when no session environment is set.
pub fn workdir() -> PathBuf {
    std::env::var_os(WORKDIR_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(WORKDIR))
}

/// The real Docker CLI invocation: the rewritten arguments with the six session proxy variables overridden on
/// the child environment with the pinned-proxy environment at `proxy_url`.
fn docker_command(docker: &Path, rewritten: &[OsString], proxy_url: &str) -> Command {
    let mut command = Command::new(docker);
    command.args(rewritten);
    command.envs(dockerd_proxy_environment_for(proxy_url));
    command
}

/// Run the Docker CLI under the shim and replace this process with it, so the status and signals are the CLI's.
pub fn run(arguments: &[OsString]) -> ExitCode {
    let identity = match SessionIdentity::for_shim(&workdir()) {
        Ok(identity) => identity,
        Err(sentence) => {
            eprintln!("holosmith-session docker-shim: {sentence}");
            return ExitCode::FAILURE;
        }
    };
    let docker = docker_binary();
    let rewritten = rewrite_arguments(arguments, &identity.user_value());
    let mut command = docker_command(&docker, &rewritten, &session_pinned_proxy_url());
    let error = command.exec();
    eprintln!(
        "holosmith-session docker-shim: could not run {}: {error}",
        docker.display()
    );
    ExitCode::from(127)
}

/// Whether `program` (argv0) is a `docker` invocation of the shim.
pub fn is_docker_argv0(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some("docker")
}

#[cfg(test)]
mod tests {
    use super::*;
    use holosmith_core::container::DOCKER_PROXY_ENV_KEYS;

    fn words(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn rendered(arguments: &[OsString], user: &str) -> Vec<String> {
        rewrite_arguments(arguments, user)
            .into_iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect()
    }

    fn rendered_args(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|word| word.to_string_lossy().into_owned())
            .collect()
    }

    fn overridden_environment(command: &Command) -> Vec<(String, String)> {
        command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value
                        .expect("the shim must set the proxy variable, not remove it")
                        .to_string_lossy()
                        .into_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn run_create_and_exec_default_to_the_session_user() {
        assert_eq!(
            rendered(&words(&["run", "--rm", "alpine", "sh"]), "1000:1000"),
            ["run", "--user", "1000:1000", "--rm", "alpine", "sh"]
        );
        assert_eq!(
            rendered(&words(&["create", "-it", "alpine"]), "1000"),
            ["create", "--user", "1000", "-it", "alpine"]
        );
        assert_eq!(
            rendered(&words(&["exec", "-it", "box", "sh"]), "1000:1000"),
            ["exec", "--user", "1000:1000", "-it", "box", "sh"]
        );
        assert_eq!(
            rendered(&words(&["container", "run", "--rm", "alpine"]), "1000:1000"),
            ["container", "run", "--user", "1000:1000", "--rm", "alpine"]
        );
    }

    #[test]
    fn an_existing_user_option_is_left_alone_in_both_spellings() {
        for arguments in [
            words(&["run", "--user", "2000", "--rm", "alpine"]),
            words(&["run", "--rm", "--user=2000", "alpine"]),
            words(&["run", "-u", "2000", "alpine"]),
            words(&["run", "-u2000", "alpine"]),
            words(&["exec", "-u", "2000", "box", "sh"]),
        ] {
            assert_eq!(
                rewrite_arguments(&arguments, "1000:1000"),
                arguments,
                "a caller's user was rewritten: {arguments:?}"
            );
        }
    }

    #[test]
    fn other_commands_and_program_arguments_are_not_rewritten() {
        for arguments in [
            words(&["build", "-t", "x", "."]),
            words(&["info"]),
            words(&["ps", "-a"]),
            words(&["container", "ls"]),
        ] {
            assert_eq!(
                rewrite_arguments(&arguments, "1000:1000"),
                arguments,
                "a command that is not run/create/exec was rewritten: {arguments:?}"
            );
        }
    }

    #[test]
    fn a_program_argument_named_user_does_not_disable_the_default() {
        assert_eq!(
            rendered(&words(&["run", "alpine", "echo", "--user"]), "1000:1000"),
            ["run", "--user", "1000:1000", "alpine", "echo", "--user"]
        );
    }

    #[test]
    fn global_options_before_the_action_are_understood() {
        assert_eq!(
            rendered(
                &words(&["--host", "unix:///sock", "run", "--rm", "alpine"]),
                "1000:1000"
            ),
            [
                "--host",
                "unix:///sock",
                "run",
                "--user",
                "1000:1000",
                "--rm",
                "alpine"
            ]
        );
        assert_eq!(
            rendered(&words(&["-H", "unix:///sock", "info"]), "1000:1000"),
            ["-H", "unix:///sock", "info"]
        );
    }

    #[test]
    fn value_taking_networking_options_do_not_hide_a_later_user_option() {
        let existing = words(&["run", "--ip", "10.0.0.2", "--user", "2000", "alpine"]);
        assert_eq!(
            rewrite_arguments(&existing, "1000:1000"),
            existing,
            "the --ip value was mistaken for the image, so --user was injected twice"
        );
        assert_eq!(
            rendered(
                &words(&["run", "--ip", "10.0.0.2", "--ip6", "fd00::2", "alpine"]),
                "1000:1000"
            ),
            [
                "run",
                "--user",
                "1000:1000",
                "--ip",
                "10.0.0.2",
                "--ip6",
                "fd00::2",
                "alpine"
            ]
        );
        let existing = words(&["run", "--net", "bridge", "-u", "2000", "alpine"]);
        assert_eq!(rewrite_arguments(&existing, "1000:1000"), existing);
    }

    #[test]
    fn every_docker_invocation_overrides_the_proxy_environment() {
        let proxy_url = "http://172.20.0.5:3129";
        let expected: Vec<(String, String)> = dockerd_proxy_environment_for(proxy_url)
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        let cases = [
            (words(&["info"]), vec!["info"]),
            (
                words(&["run", "alpine"]),
                vec!["run", "--user", "1000:1000", "alpine"],
            ),
        ];
        for (arguments, expected_arguments) in cases {
            let rewritten = rewrite_arguments(&arguments, "1000:1000");
            let command = docker_command(Path::new("/usr/bin/docker"), &rewritten, proxy_url);
            assert_eq!(rendered_args(&command), expected_arguments);
            let mut overridden = overridden_environment(&command);
            overridden.sort();
            let mut expected = expected.clone();
            expected.sort();
            assert_eq!(overridden, expected);
        }
    }

    #[test]
    fn the_overridden_proxy_variables_are_the_daemons_own() {
        let daemon: Vec<&str> =
            holosmith_core::container::dockerd_proxy_environment_for("http://pinned-proxy:3129")
                .into_iter()
                .map(|(key, _)| key)
                .collect();
        assert_eq!(daemon, DOCKER_PROXY_ENV_KEYS);
    }

    #[test]
    fn the_shim_produces_the_real_commands_argv() {
        // The pure rewrite is the whole contract; this is the same call the process makes before `exec`.
        let args = words(&["run", "-v", "/a:/b", "alpine"]);
        assert_eq!(
            rendered(&args, "1000:1000"),
            ["run", "--user", "1000:1000", "-v", "/a:/b", "alpine"]
        );
    }
}
