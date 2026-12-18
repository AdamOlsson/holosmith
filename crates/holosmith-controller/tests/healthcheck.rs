//! The controller binary's `--healthcheck` mode: load config, probe `/api/health`, exit 0 or 1.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "holosmith-controller-healthcheck-{label}-{}",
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

fn config_file(dir: &TempDir, listen: SocketAddr, data_root: &Path) -> PathBuf {
    let path = dir.path().join("config.toml");
    let body = format!(
        "control_listen = \"{listen}\"\ndata_root = \"{}\"\nprojects_root = \"{}\"\n",
        data_root.display(),
        dir.path().join("projects").display()
    );
    std::fs::write(&path, body).expect("config is writable");
    path
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_holosmith-controller"))
        .args(args)
        .output()
        .expect("controller binary runs")
}

/// A health server answering one response and closing.
fn server(response: String) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("loopback port");
    let address = listener.local_addr().expect("bound address");
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0_u8; 512];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(response.as_bytes());
        }
    });
    address
}

fn health_response(name: &str) -> String {
    let body = format!(
        r#"{{"name":"{name}","version":"0.1.2","uptime_s":0,"machine_name":"local","draining":false}}"#
    );
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn healthcheck_passes_against_a_holosmith_health_answer() {
    let dir = TempDir::new("pass");
    let listen = server(health_response("holosmith"));
    let data_root = dir.path().join("data");
    let config = config_file(&dir, listen, &data_root);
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
    assert!(
        !data_root.exists(),
        "healthcheck created the data root at {}",
        data_root.display()
    );
}

#[test]
fn healthcheck_fails_for_an_impostor_or_malformed_payload() {
    for response in [
        health_response("other"),
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_string(),
        "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
    ] {
        let dir = TempDir::new("bad-payload");
        let listen = server(response);
        let config = config_file(&dir, listen, &dir.path().join("data"));
        let output = run(&[
            "--config",
            config.to_str().expect("UTF-8 temp path"),
            "--healthcheck",
        ]);
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.trim().is_empty(), "failure must be named on stderr");
    }
}

#[test]
fn healthcheck_fails_when_no_listener_answers() {
    let dir = TempDir::new("down");
    // Reserve and release a port so nothing is listening there.
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let config = config_file(
        &dir,
        format!("127.0.0.1:{port}")
            .parse()
            .expect("a loopback address"),
        &dir.path().join("data"),
    );
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--healthcheck",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("GET /api/health"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn healthcheck_fails_on_an_invalid_config_without_creating_the_data_root() {
    let dir = TempDir::new("invalid");
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "data_root = 5\n").expect("writable");
    let data_root = dir.path().join("data");
    assert!(!data_root.exists());
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--healthcheck",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("data_root"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!data_root.exists());
}

#[test]
fn healthcheck_honors_the_port_override() {
    let dir = TempDir::new("port");
    let live = server(health_response("holosmith"));
    let dead_port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    // The config names a dead port; the override names the live server.
    let config = config_file(
        &dir,
        format!("127.0.0.1:{dead_port}")
            .parse()
            .expect("a loopback address"),
        &dir.path().join("data"),
    );
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--port",
        &live.port().to_string(),
        "--healthcheck",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // And the reverse: config live, override dead.
    let dir = TempDir::new("port-reverse");
    let config = config_file(&dir, live, &dir.path().join("data"));
    let output = run(&[
        "--config",
        config.to_str().expect("UTF-8 temp path"),
        "--port",
        &dead_port.to_string(),
        "--healthcheck",
    ]);
    assert_eq!(output.status.code(), Some(1));
}
