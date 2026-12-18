//! The Docker CLI shim as a process: it wraps a fake `/usr/bin/docker`, defaults `--user` for run/create/exec, and
//! hands the real CLI's status back unchanged.

use std::ffi::OsString;
use std::os::unix::fs::symlink;
use std::process::Command;

mod support;
use support::Scratch;

fn fake_docker(scratch: &Scratch, status: i32) -> (std::path::PathBuf, std::path::PathBuf) {
    let log = scratch.path().join("docker.argv");
    let log_literal = log.display().to_string();
    let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{log_literal}'\nexit {status}\n");
    let docker = scratch.write_executable("docker", &script);
    (docker, log)
}

fn logged(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn run_shim(
    scratch: &Scratch,
    docker: &std::path::Path,
    program: &std::path::Path,
    arguments: &[&str],
) -> std::process::Output {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .env("HOLOSMITH_DOCKER_BIN", docker)
        .env("HOLOSMITH_SESSION_UID", "1000")
        .env("HOLOSMITH_SESSION_GID", "1000")
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path());
    command.output().expect("shim runs")
}

#[test]
fn the_shim_wraps_run_and_propagates_the_real_clis_exit_status() {
    let scratch = Scratch::new("shim-run");
    let (docker, log) = fake_docker(&scratch, 7);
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
    let (docker, log) = fake_docker(&scratch, 0);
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
    let (docker, log) = fake_docker(&scratch, 0);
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
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path());
    let output = command.output().expect("symlinked shim runs");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(logged(&log), ["create", "--user", "1000:1000", "alpine"]);
}

#[test]
fn the_shim_can_be_invoked_with_a_leading_separator() {
    let scratch = Scratch::new("shim-separator");
    let (docker, log) = fake_docker(&scratch, 0);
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
