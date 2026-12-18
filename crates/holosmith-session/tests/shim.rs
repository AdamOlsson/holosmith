//! The Docker CLI shim as a process: it wraps a fake `/usr/bin/docker`, defaults `--user` for run/create/exec, and
//! hands the real CLI's status back unchanged.

use holosmith_core::container::PINNED_NO_PROXY;
use std::ffi::OsString;
use std::os::unix::fs::symlink;
use std::process::Command;

mod support;
use support::Scratch;

const PINNED_PROXY_URL: &str = "http://127.0.0.1:3129";

const PROXY_SENTINELS: [(&str, &str); 6] = [
    ("HTTP_PROXY", "http://agent-http:3128"),
    ("HTTPS_PROXY", "http://agent-https:3128"),
    ("http_proxy", "http://agent-http-lower:3128"),
    ("https_proxy", "http://agent-https-lower:3128"),
    ("NO_PROXY", "agent-no-proxy"),
    ("no_proxy", "agent-no-proxy-lower"),
];

fn fake_docker(
    scratch: &Scratch,
    status: i32,
) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let log = scratch.path().join("docker.argv");
    let env_log = scratch.path().join("docker.env");
    let log_literal = log.display().to_string();
    let env_literal = env_log.display().to_string();
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{log_literal}'\nenv > '{env_literal}'\nexit {status}\n"
    );
    let docker = scratch.write_executable("docker", &script);
    (docker, log, env_log)
}

fn expected_pinned_proxy_environment() -> Vec<(String, String)> {
    holosmith_core::container::dockerd_proxy_environment_for(PINNED_PROXY_URL)
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

fn logged(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn shim_command(
    scratch: &Scratch,
    docker: &std::path::Path,
    program: &std::path::Path,
    arguments: &[&str],
) -> Command {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .env("HOLOSMITH_DOCKER_BIN", docker)
        .env("HOLOSMITH_SESSION_UID", "1000")
        .env("HOLOSMITH_SESSION_GID", "1000")
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path())
        .env("HOLOSMITH_SESSION_PINNED_PROXY", PINNED_PROXY_URL);
    command
}

fn run_shim(
    scratch: &Scratch,
    docker: &std::path::Path,
    program: &std::path::Path,
    arguments: &[&str],
) -> std::process::Output {
    shim_command(scratch, docker, program, arguments)
        .output()
        .expect("shim runs")
}

#[test]
fn the_shim_wraps_run_and_propagates_the_real_clis_exit_status() {
    let scratch = Scratch::new("shim-run");
    let (docker, log, _) = fake_docker(&scratch, 7);
    let output = run_shim(
        &scratch,
        &docker,
        std::path::Path::new(env!("CARGO_BIN_EXE_holosmith-session")),
        &["docker-shim", "run", "--rm", "alpine", "sh"],
    );
    assert_eq!(output.status.code(), Some(7), "{output:?}");
    assert_eq!(
        logged(&log),
        ["run", "--user", "1000:1000", "--rm", "alpine", "sh"]
    );
}

#[test]
fn the_shim_leaves_a_callers_user_alone_and_does_not_touch_other_commands() {
    let scratch = Scratch::new("shim-existing");
    let (docker, log, _) = fake_docker(&scratch, 0);
    let program = std::path::Path::new(env!("CARGO_BIN_EXE_holosmith-session"));
    let output = run_shim(
        &scratch,
        &docker,
        program,
        &["docker-shim", "run", "--user", "2000", "alpine"],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(logged(&log), ["run", "--user", "2000", "alpine"]);

    let output = run_shim(&scratch, &docker, program, &["docker-shim", "info"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(logged(&log), ["info"]);
}

#[test]
fn a_docker_argv0_reaches_the_shim() {
    let scratch = Scratch::new("shim-argv0");
    let (docker, log, _) = fake_docker(&scratch, 0);
    let bin = scratch.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    let symlink_path = bin.join("docker");
    symlink(env!("CARGO_BIN_EXE_holosmith-session"), &symlink_path).expect("symlink");
    let mut command = Command::new(&symlink_path);
    command
        .args(["create", "alpine"])
        .env("HOLOSMITH_DOCKER_BIN", &docker)
        .env("HOLOSMITH_SESSION_UID", "1000")
        .env("HOLOSMITH_SESSION_GID", "1000")
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path())
        .env("HOLOSMITH_SESSION_PINNED_PROXY", PINNED_PROXY_URL);
    let output = command.output().expect("symlinked shim runs");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(logged(&log), ["create", "--user", "1000:1000", "alpine"]);
}

#[test]
fn the_shim_can_be_invoked_with_a_leading_separator() {
    let scratch = Scratch::new("shim-separator");
    let (docker, log, _) = fake_docker(&scratch, 0);
    let arguments: Vec<OsString> = ["docker-shim", "--", "exec", "-it", "box", "sh"]
        .into_iter()
        .map(OsString::from)
        .collect();
    let output = run_shim(
        &scratch,
        &docker,
        std::path::Path::new(env!("CARGO_BIN_EXE_holosmith-session")),
        &arguments
            .iter()
            .map(|word| word.to_str().expect("UTF-8"))
            .collect::<Vec<_>>(),
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        logged(&log),
        ["exec", "--user", "1000:1000", "-it", "box", "sh"]
    );
}

#[test]
fn the_shim_overrides_proxy_variables_for_every_command_and_keeps_other_environment() {
    let scratch = Scratch::new("shim-proxy-env");
    let (docker, log, env_log) = fake_docker(&scratch, 0);
    let program = std::path::Path::new(env!("CARGO_BIN_EXE_holosmith-session"));
    let docker_config = scratch.path().join("docker-config");
    let cases: [(&[&str], &[&str]); 4] = [
        (&["docker-shim", "info"], &["info"]),
        (
            &["docker-shim", "build", "-t", "x", "."],
            &["build", "-t", "x", "."],
        ),
        (
            &["docker-shim", "run", "--user", "2000", "alpine"],
            &["run", "--user", "2000", "alpine"],
        ),
        (
            &["docker-shim", "run", "--rm", "alpine"],
            &["run", "--user", "1000:1000", "--rm", "alpine"],
        ),
    ];
    for (arguments, expected_argv) in cases {
        let mut command = shim_command(&scratch, &docker, program, arguments);
        for (key, value) in PROXY_SENTINELS {
            command.env(key, value);
        }
        let output = command
            .env("DOCKER_CONFIG", &docker_config)
            .env("SHIM_SENTINEL", "keep")
            .output()
            .expect("shim runs");
        assert_eq!(output.status.code(), Some(0), "{arguments:?}: {output:?}");
        assert_eq!(logged(&log), expected_argv, "{arguments:?}");
        let environment = std::fs::read_to_string(&env_log).expect("docker env recorded");
        let lines: Vec<&str> = environment.lines().collect();
        for (key, expected) in expected_pinned_proxy_environment() {
            let line = format!("{key}={expected}");
            assert!(
                lines.contains(&line.as_str()),
                "{key} was not set to the pinned proxy for {arguments:?}: {environment}"
            );
        }
        for (key, sentinel) in PROXY_SENTINELS {
            let line = format!("{key}={sentinel}");
            assert!(
                !lines.contains(&line.as_str()),
                "the agent's {key} leaked into the Docker CLI for {arguments:?}: {environment}"
            );
        }
        assert!(
            environment
                .lines()
                .any(|line| line == format!("DOCKER_CONFIG={}", docker_config.display())),
            "DOCKER_CONFIG was dropped: {environment}"
        );
        assert!(
            environment.lines().any(|line| line == "SHIM_SENTINEL=keep"),
            "an unrelated variable was dropped: {environment}"
        );
        assert!(
            environment
                .lines()
                .any(|line| line == "HOLOSMITH_SESSION_UID=1000"),
            "the session identity was dropped: {environment}"
        );
    }
}

#[test]
fn the_shim_resolves_a_hostname_pinned_proxy_for_the_docker_cli() {
    let scratch = Scratch::new("shim-hostname-proxy");
    let (docker, _log, env_log) = fake_docker(&scratch, 0);
    let mut command = shim_command(
        &scratch,
        &docker,
        std::path::Path::new(env!("CARGO_BIN_EXE_holosmith-session")),
        &["docker-shim", "info"],
    );
    command.env("HOLOSMITH_SESSION_PINNED_PROXY", "http://localhost:3129");
    let output = command.output().expect("shim runs");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let environment = std::fs::read_to_string(&env_log).expect("docker env recorded");
    let lines: Vec<&str> = environment.lines().collect();
    let proxy_value = |key: &str| {
        let prefix = format!("{key}=");
        let values: Vec<&str> = lines
            .iter()
            .filter_map(|line| line.strip_prefix(&prefix))
            .collect();
        assert_eq!(values.len(), 1, "{key} was not set once: {environment}");
        values[0]
    };
    let resolved = proxy_value("HTTPS_PROXY");
    assert!(
        resolved == "http://127.0.0.1:3129" || resolved == "http://[::1]:3129",
        "HOLOSMITH_SESSION_PINNED_PROXY hostname was not resolved: {environment}"
    );
    for key in ["HTTP_PROXY", "http_proxy", "https_proxy"] {
        assert_eq!(
            proxy_value(key),
            resolved,
            "{key} did not carry the resolved pinned proxy: {environment}"
        );
    }
    for key in ["NO_PROXY", "no_proxy"] {
        assert_eq!(
            proxy_value(key),
            PINNED_NO_PROXY,
            "{key} did not carry the pinned no-proxy list: {environment}"
        );
    }
}

#[test]
fn the_shim_leaves_the_agent_shell_proxy_environment_untouched() {
    let scratch = Scratch::new("shim-shell-env");
    let (docker, _log, env_log) = fake_docker(&scratch, 7);
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            concat!(
                "\"$1\" docker-shim info >/dev/null\n",
                "status=$?\n",
                "printf '%s|%s|%s|%s|%s|%s' ",
                "\"$HTTP_PROXY\" \"$HTTPS_PROXY\" \"$http_proxy\" \"$https_proxy\" \"$NO_PROXY\" \"$no_proxy\"\n",
                "exit \"$status\"\n",
            ),
            "sh",
            env!("CARGO_BIN_EXE_holosmith-session"),
        ])
        .env("HOLOSMITH_DOCKER_BIN", &docker)
        .env("HOLOSMITH_SESSION_UID", "1000")
        .env("HOLOSMITH_SESSION_GID", "1000")
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path())
        .env("HOLOSMITH_SESSION_PINNED_PROXY", PINNED_PROXY_URL);
    for (key, value) in PROXY_SENTINELS {
        command.env(key, value);
    }
    let output = command.output().expect("shell runs the shim");
    assert_eq!(
        output.status.code(),
        Some(7),
        "the shim's exit status was not preserved through chaining: {output:?}"
    );
    let expected = PROXY_SENTINELS
        .iter()
        .map(|(_, value)| *value)
        .collect::<Vec<_>>()
        .join("|");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        expected,
        "the shim altered the agent shell's proxy environment"
    );
    let environment = std::fs::read_to_string(&env_log).expect("docker env recorded");
    let lines: Vec<&str> = environment.lines().collect();
    for (key, expected) in expected_pinned_proxy_environment() {
        let line = format!("{key}={expected}");
        assert!(
            lines.contains(&line.as_str()),
            "{key} was not set to the pinned proxy while the shell kept it: {environment}"
        );
    }
    for (key, sentinel) in PROXY_SENTINELS {
        let line = format!("{key}={sentinel}");
        assert!(
            !lines.contains(&line.as_str()),
            "the agent's {key} leaked into the Docker CLI while the shell kept it: {environment}"
        );
    }
}
