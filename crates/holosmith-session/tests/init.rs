//! `session-init` as a process: it starts a stand-in daemon, waits for its socket, makes it accessible, and execs
//! the command after `--` with the session identity.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod support;
use support::Scratch;

fn free_socket_path(scratch: &Scratch) -> std::path::PathBuf {
    scratch.path().join("docker.sock")
}

#[test]
fn session_init_starts_the_daemon_waits_for_the_socket_and_execs_the_command() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("SKIP session_init: no python3 to bind a stand-in Unix socket");
        return;
    }
    let scratch = Scratch::new("init");
    let socket = free_socket_path(&scratch);
    let daemon_log = scratch.path().join("daemon.argv");
    let daemon_pid = scratch.path().join("daemon.pid");
    let daemon_env = scratch.path().join("daemon.env");
    let daemon_log_literal = daemon_log.display().to_string();
    let daemon_pid_literal = daemon_pid.display().to_string();
    let daemon_env_literal = daemon_env.display().to_string();
    let socket_literal = socket.display().to_string();
    let config_root = scratch.path().join("root");
    let docker_config = scratch.path().join("docker-config");
    let daemon_script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{daemon_log_literal}'\nprintf 'HTTP_PROXY=%s\\nHTTPS_PROXY=%s\\nNO_PROXY=%s\\n' \"$HTTP_PROXY\" \"$HTTPS_PROXY\" \"$NO_PROXY\" > '{daemon_env_literal}'\nprintf '%s\\n' \"$$\" > '{daemon_pid_literal}'\nexec python3 -c 'import socket,sys,time; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(); time.sleep(30)' '{socket_literal}'\n"
    );
    let daemon = scratch.write_executable("dockerd", &daemon_script);
    let command_log = scratch.path().join("command.env");
    let command_script = format!(
        "#!/bin/sh\nprintf 'uid=%s\\n' \"$(id -u)\" > '{0}'\nprintf 'gid=%s\\n' \"$(id -g)\" >> '{0}'\nprintf 'home=%s\\n' \"$HOME\" >> '{0}'\nprintf 'helper=%s\\n' \"$HOLOSMITH_SESSION_HELPER\" >> '{0}'\nprintf 'docker_host=%s\\n' \"$DOCKER_HOST\" >> '{0}'\nprintf 'docker_config=%s\\n' \"$DOCKER_CONFIG\" >> '{0}'\nprintf 'socket_mode=%s\\n' \"$(stat -c '%a' '{1}')\" >> '{0}'\nprintf 'buildkit=%s\\n' \"$DOCKER_BUILDKIT\" >> '{0}'\nprintf 'build_cache=%s\\n' \"$HOLOSMITH_BUILD_CACHE\" >> '{0}'\nexit 23\n",
        command_log.display(),
        socket_literal,
    );
    let command = scratch.write_executable("command", &command_script);
    let decoy_home = scratch.path().join("decoy-home");
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith-session"))
        .args(["session-init", "--"])
        .arg(&command)
        .arg("arg-one")
        .env("HOME", &decoy_home)
        .env("HOLOSMITH_SESSION_DOCKERD", &daemon)
        .env("HOLOSMITH_SESSION_DOCKER_SOCKET", &socket)
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path())
        .env(
            "HOLOSMITH_SESSION_DOCKER_DATA_ROOT",
            scratch.path().join("docker-data"),
        )
        .env(
            "HOLOSMITH_SESSION_DOCKER_EXEC_ROOT",
            scratch.path().join("docker-exec"),
        )
        .env("HOLOSMITH_SESSION_ROOT", &config_root)
        .env("HOLOSMITH_SESSION_DOCKER_CONFIG", &docker_config)
        .env("HOLOSMITH_SESSION_PINNED_PROXY", "http://127.0.0.1:3129")
        // Isolate from both the real mounted default root and any ambient session variable this test runs with.
        .env(
            "HOLOSMITH_SESSION_BUILD_CACHE",
            scratch.path().join("absent-cache"),
        )
        .env("HOLOSMITH_BUILD_CACHE", "/ambient/session-cache")
        .output()
        .expect("session-init runs");
    let pid = std::fs::read_to_string(&daemon_pid)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !pid.is_empty() {
        let _ = Command::new("kill")
            .args(["-9", &pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    assert_eq!(
        output.status.code(),
        Some(23),
        "session-init did not exit with the command's status: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let daemon_arguments: Vec<String> = std::fs::read_to_string(&daemon_log)
        .expect("daemon recorded its argv")
        .lines()
        .map(str::to_string)
        .collect();
    assert!(
        daemon_arguments
            .windows(2)
            .any(|pair| pair[0] == "--host" && pair[1] == format!("unix://{}", socket.display())),
        "dockerd was not pointed at the session socket: {daemon_arguments:?}"
    );
    let recorded = std::fs::read_to_string(&command_log).expect("command ran");
    let uid = holosmith_core::identity::euid().expect("euid");
    assert!(recorded.contains(&format!("uid={uid}\n")), "{recorded}");
    let home = recorded
        .lines()
        .find_map(|line| line.strip_prefix("home="))
        .expect("the command recorded its HOME");
    let expected_home = holosmith_session::docker::home_directory_for(uid);
    assert_eq!(
        std::path::Path::new(home),
        expected_home.as_path(),
        "session-init gave the command HOME {home:?} instead of uid {uid}'s password-entry home {} (decoy was {}): {recorded}",
        expected_home.display(),
        decoy_home.display()
    );
    assert!(
        recorded.contains(&format!("docker_host=unix://{}\n", socket.display())),
        "{recorded}"
    );
    assert!(
        recorded.contains("socket_mode=660\n"),
        "the socket was not made accessible: {recorded}"
    );
    assert!(
        recorded.contains(&format!(
            "helper={}\n",
            env!("CARGO_BIN_EXE_holosmith-session")
        )),
        "{recorded}"
    );
    let daemon_environment = std::fs::read_to_string(&daemon_env).expect("daemon env recorded");
    assert!(
        daemon_environment.contains("HTTPS_PROXY=http://127.0.0.1:3129\n"),
        "dockerd did not carry the pinned proxy: {daemon_environment}"
    );
    assert!(
        daemon_environment
            .contains("NO_PROXY=localhost,127.0.0.1,::1,key-proxy,mcp-proxy,egress-proxy\n"),
        "dockerd lost the direct-host exemptions: {daemon_environment}"
    );
    let apt =
        std::fs::read_to_string(config_root.join("etc/apt/apt.conf.d/99holosmith-pinned-proxy"))
            .expect("apt proxy config written");
    assert!(
        apt.contains("Acquire::http::Proxy \"http://127.0.0.1:3129\";"),
        "{apt}"
    );
    let npm = std::fs::read_to_string(config_root.join("usr/local/etc/npmrc"))
        .expect("npm proxy config written");
    assert!(npm.contains("proxy=http://127.0.0.1:3129"), "{npm}");
    let docker = std::fs::read_to_string(docker_config.join("config.json"))
        .expect("Docker CLI proxy config written");
    assert!(
        docker.contains("\"httpProxy\":\"http://127.0.0.1:3129\""),
        "{docker}"
    );
    assert!(
        recorded.contains(&format!("docker_config={}\n", docker_config.display())),
        "{recorded}"
    );
    assert!(
        recorded.contains("buildkit=1\n"),
        "a session did not default the Docker CLI to BuildKit: {recorded}"
    );
    assert!(
        recorded.contains("build_cache=\n"),
        "a session without a mounted build cache exported the ambient or mounted value: {recorded}"
    );
}

#[test]
fn session_init_exports_a_mounted_build_cache_to_the_command() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("SKIP session_init: no python3 to bind a stand-in Unix socket");
        return;
    }
    let scratch = Scratch::new("init-build-cache");
    let socket = free_socket_path(&scratch);
    let socket_literal = socket.display().to_string();
    let daemon_pid = scratch.path().join("daemon.pid");
    let daemon_pid_literal = daemon_pid.display().to_string();
    let daemon_script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$$\" > '{daemon_pid_literal}'\nexec python3 -c 'import socket,sys,time; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(); time.sleep(30)' '{socket_literal}'\n"
    );
    let daemon = scratch.write_executable("dockerd", &daemon_script);
    let command_log = scratch.path().join("command.log");
    let command_script = format!(
        "#!/bin/sh\nprintf 'build_cache=%s\\n' \"$HOLOSMITH_BUILD_CACHE\" > '{}'\nexit 0\n",
        command_log.display()
    );
    let command = scratch.write_executable("command", &command_script);
    let cache_root = scratch.path().join("mounted-cache");
    std::fs::create_dir_all(cache_root.join("base")).expect("base cache scope");
    std::fs::write(
        cache_root.join("base/index.json"),
        r#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":[]}"#,
    )
    .expect("base cache index");
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith-session"))
        .args(["session-init", "--"])
        .arg(&command)
        .env("HOLOSMITH_SESSION_DOCKERD", &daemon)
        .env("HOLOSMITH_SESSION_DOCKER_SOCKET", &socket)
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path())
        .env(
            "HOLOSMITH_SESSION_DOCKER_DATA_ROOT",
            scratch.path().join("docker-data"),
        )
        .env(
            "HOLOSMITH_SESSION_DOCKER_EXEC_ROOT",
            scratch.path().join("docker-exec"),
        )
        .env("HOLOSMITH_SESSION_ROOT", scratch.path().join("root"))
        .env(
            "HOLOSMITH_SESSION_DOCKER_CONFIG",
            scratch.path().join("docker-config"),
        )
        .env("HOLOSMITH_SESSION_PINNED_PROXY", "http://127.0.0.1:3129")
        .env("HOLOSMITH_SESSION_BUILD_CACHE", &cache_root)
        .env("HOLOSMITH_BUILD_CACHE", "/ambient/session-cache")
        .output()
        .expect("session-init runs");
    let pid = std::fs::read_to_string(&daemon_pid)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !pid.is_empty() {
        let _ = Command::new("kill")
            .args(["-9", &pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    assert_eq!(
        output.status.code(),
        Some(0),
        "session-init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recorded = std::fs::read_to_string(&command_log).expect("command log");
    assert_eq!(
        recorded,
        format!("build_cache={}\n", cache_root.display()),
        "the mounted build cache root was not exported"
    );
}

#[test]
fn session_init_fails_when_the_daemon_exits_before_its_socket_appears() {
    let scratch = Scratch::new("init-fail");
    let socket = free_socket_path(&scratch);
    let daemon = scratch.write_executable("dockerd", "#!/bin/sh\nexit 3\n");
    let command = scratch.write_executable("command", "#!/bin/sh\nexit 0\n");
    let started = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith-session"))
        .args(["session-init", "--"])
        .arg(&command)
        .env("HOLOSMITH_SESSION_DOCKERD", &daemon)
        .env("HOLOSMITH_SESSION_DOCKER_SOCKET", &socket)
        .env("HOLOSMITH_SESSION_WORKDIR", scratch.path())
        .env(
            "HOLOSMITH_SESSION_DOCKER_DATA_ROOT",
            scratch.path().join("docker-data"),
        )
        .env(
            "HOLOSMITH_SESSION_DOCKER_EXEC_ROOT",
            scratch.path().join("docker-exec"),
        )
        .env("HOLOSMITH_SESSION_ROOT", scratch.path().join("root"))
        .env(
            "HOLOSMITH_SESSION_DOCKER_CONFIG",
            scratch.path().join("docker-config"),
        )
        .output()
        .expect("session-init runs");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "an exited daemon should fail at once, not at the socket timeout"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("exited before"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn session_init_refuses_an_empty_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith-session"))
        .args(["session-init", "--"])
        .output()
        .expect("session-init runs");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no pty/pi command"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn session_init_help_uses_the_program_name_it_was_invoked_as() {
    let scratch = Scratch::new("init-help");
    let link = scratch.path().join("holosmith");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_holosmith-session"), &link)
        .expect("the symlink is creatable");
    let output = Command::new(&link)
        .args(["session-init", "--help"])
        .output()
        .expect("the symlinked helper runs");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Usage: holosmith session-init -- <pty/pi command>"),
        "the help does not name the invoked program: {stdout}"
    );
}
