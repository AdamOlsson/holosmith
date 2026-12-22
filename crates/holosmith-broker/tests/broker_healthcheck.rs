//! The broker binary's `--healthcheck` mode: bounded Ping/Pong over its configured Unix socket.

use std::io::Write;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use holosmith_core::broker_protocol::{
    Operation, Outcome, Reply, Request, read_frame, write_frame,
};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "holosmith-broker-healthcheck-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_holosmith-broker"))
        .args(args)
        .output()
        .expect("broker binary runs")
}

fn config_in(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("config.toml");
    let body = format!(
        "data_root = \"{}\"\nprojects_root = \"{}\"\n",
        dir.path().join("data").display(),
        dir.path().join("projects").display()
    );
    std::fs::write(&path, body).expect("config is writable");
    path
}

/// A fake broker that answers the first Ping with `reply`.
fn fake_broker(socket: &Path, reply: Option<Reply>, accept_only: bool) {
    let listener = UnixListener::bind(socket).expect("socket is bindable");
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        if accept_only {
            std::thread::sleep(Duration::from_secs(5));
            return;
        }
        let request: Request = read_frame(&mut stream)
            .ok()
            .flatten()
            .expect("one Ping arrives");
        assert_eq!(request.operation, Operation::Ping);
        if let Some(reply) = reply {
            write_frame(&mut stream, &reply).expect("reply is writable");
            let _ = stream.flush();
        }
    });
}

#[test]
fn healthcheck_passes_on_a_pong_and_honors_the_socket_flag() {
    let dir = TempDir::new("pass");
    let socket = dir.path().join("broker.sock");
    fake_broker(&socket, Some(Reply::pong(1)), false);
    let config = config_in(&dir);
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--socket",
        socket.to_str().expect("UTF-8 temp path"),
        "--healthcheck",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn healthcheck_uses_the_configured_data_root_socket_by_default() {
    let dir = TempDir::new("default-socket");
    let run_dir = dir.path().join("data").join("run");
    std::fs::create_dir_all(&run_dir).expect("run dir is creatable");
    let socket = run_dir.join("broker.sock");
    fake_broker(&socket, Some(Reply::pong(1)), false);
    let config = config_in(&dir);
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--healthcheck",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn healthcheck_fails_on_a_missing_socket_or_a_wrong_reply() {
    let dir = TempDir::new("fail");
    let config = config_in(&dir);
    let missing = dir.path().join("missing.sock");
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--socket",
        missing.to_str().expect("UTF-8 temp path"),
        "--healthcheck",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("missing.sock"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    for reply in [
        Some(Reply {
            id: 1,
            outcome: Outcome::Ok,
        }),
        Some(Reply::pong(2)),
        None,
    ] {
        let socket = dir
            .path()
            .join(format!("wrong-{}.sock", reply.as_ref().map_or(0, |_| 1)));
        let _ = std::fs::remove_file(&socket);
        fake_broker(&socket, reply, false);
        let output = run(&[
            "--config",
            config.to_str().expect("UTF-8 temp path"),
            "--socket",
            socket.to_str().expect("UTF-8 temp path"),
            "--healthcheck",
        ]);
        assert_eq!(output.status.code(), Some(1), "reply accepted");
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn starting_the_broker_stages_the_helper_under_the_data_root() {
    let dir = TempDir::new("stage-helper");
    let config = config_in(&dir);
    let source = dir.path().join("holosmith-source");
    std::fs::write(&source, b"staged helper bytes").expect("helper source");
    let deployment = dir.path().join("deployment");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&deployment).expect("deployment checkout");
    std::fs::write(deployment.join("compose.yaml"), "name: test\n").expect("compose file");
    std::fs::create_dir_all(deployment.join(".git")).expect(".git directory");
    std::fs::create_dir_all(&home).expect("home");
    let data = dir.path().join("data");
    let socket = data.join("run/broker.sock");
    let expected = holosmith_core::container::session_helper_path(&data);
    let mut child = Command::new(env!("CARGO_BIN_EXE_holosmith-broker"))
        .args([
            "--config",
            config.to_str().expect("UTF-8 temp path"),
            "--data-dir",
            data.to_str().expect("UTF-8 temp path"),
            "--helper",
            source.to_str().expect("UTF-8 temp path"),
            "--product-binary",
            source.to_str().expect("UTF-8 temp path"),
        ])
        .env("HOLOSMITH_DEPLOYMENT_ROOT", &deployment)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the broker binary starts");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ready = false;
    while Instant::now() < deadline {
        if expected.is_file() && socket.exists() {
            ready = true;
            break;
        }
        if let Some(status) = child.try_wait().expect("the broker child is readable") {
            panic!("the broker exited before serving ({status})");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        ready,
        "the broker did not stage the helper and bind its socket"
    );
    assert_eq!(
        std::fs::read(&expected).expect("staged helper is readable"),
        b"staged helper bytes"
    );
}

#[test]
fn starting_the_broker_without_the_deployment_environment_refuses() {
    let dir = TempDir::new("missing-update-env");
    let config = config_in(&dir);
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith-broker"))
        .args(["--config", config.to_str().expect("UTF-8 temp path")])
        .env_remove("HOLOSMITH_DEPLOYMENT_ROOT")
        .env_remove("HOME")
        .output()
        .expect("the broker binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    assert!(stderr.contains("HOLOSMITH_DEPLOYMENT_ROOT"), "{stderr}");
    assert!(stderr.contains("HOME"), "{stderr}");
    assert!(stderr.contains("restart the broker"), "{stderr}");
}

#[test]
fn healthcheck_is_bounded_when_the_broker_never_answers() {
    let dir = TempDir::new("bounded");
    let socket = dir.path().join("silent.sock");
    fake_broker(&socket, None, true);
    let config = config_in(&dir);
    let started = Instant::now();
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--socket",
        socket.to_str().expect("UTF-8 temp path"),
        "--healthcheck",
    ]);
    let elapsed = started.elapsed();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        elapsed < Duration::from_secs(6),
        "healthcheck took {elapsed:?}"
    );
}
