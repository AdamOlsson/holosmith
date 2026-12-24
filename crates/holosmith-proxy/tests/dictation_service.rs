//! `holosmith-proxy dictation`: the executable's startup gate, HTTP contract, fixed worker spawn argv/environment
//! and clean shutdown, driven with a stand-in `holosmith-dictation-worker` script on `PATH` and no whisper binary.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "holosmith-dictation-service-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the scratch directory is creatable");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Running {
    child: Child,
}

impl Running {
    fn wait_exit(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait().expect("try_wait on the service") {
                Some(status) => return Some(status),
                None if Instant::now() >= deadline => return None,
                None => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    fn terminate(&mut self) -> ExitStatus {
        if let Some(status) = self.child.try_wait().expect("try_wait on the service") {
            return status;
        }
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(self.child.id().to_string())
            .status();
        if let Some(status) = self.wait_exit(Duration::from_secs(5)) {
            return status;
        }
        let _ = self.child.kill();
        self.child.wait().expect("the service is reaped")
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(self.child.id().to_string())
            .status();
        if self.wait_exit(Duration::from_secs(2)).is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/dictation")
        .join(name)
}

fn fake_bin(scratch: &Scratch) -> PathBuf {
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("the fake bin directory is creatable");
    let worker = bin.join("holosmith-dictation-worker");
    fs::copy(fixture_path("fake-worker"), &worker).expect("the fake worker copies");
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o755))
        .expect("the fake worker is executable");
    bin
}

fn free_addr() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free loopback port");
    let addr = listener.local_addr().expect("a listener address");
    drop(listener);
    addr
}

fn write_config(scratch: &Scratch, data_root: &Path, dictation: &str) -> PathBuf {
    let path = scratch.path().join("config.toml");
    let text = format!(
        "data_root = {data_root:?}\nprojects_root = {:?}\n{dictation}",
        scratch.path().join("projects")
    );
    fs::write(&path, text).expect("the config file is writable");
    path
}

fn write_model(data_root: &Path) -> PathBuf {
    let dir = data_root.join("dictation");
    fs::create_dir_all(&dir).expect("the model directory is creatable");
    let model = dir.join("model.bin");
    fs::write(&model, b"stand-in model bytes").expect("the model file is writable");
    model
}

fn start_service(config: &Path, addr: SocketAddr, bin: &Path) -> Running {
    let child = Command::new(env!("CARGO_BIN_EXE_holosmith-proxy"))
        .arg("--config")
        .arg(config)
        .arg("dictation")
        .arg("--listen")
        .arg(addr.to_string())
        .env("PATH", bin.display().to_string())
        .env("HOLOSMITH_TEST_INHERITED", "must-not-reach-worker")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("holosmith-proxy starts");
    Running { child }
}

fn parse_response(text: &str) -> (u16, String) {
    let (head, body) = text
        .split_once("\r\n\r\n")
        .expect("the response has a head and body");
    let status = head
        .lines()
        .next()
        .expect("a status line")
        .split(' ')
        .nth(1)
        .expect("a status code")
        .parse::<u16>()
        .expect("a numeric status");
    assert!(
        head.lines()
            .any(|line| line.eq_ignore_ascii_case("Connection: close")),
        "missing Connection: close: {head}"
    );
    assert!(
        head.lines()
            .any(|line| line.eq_ignore_ascii_case("Content-Type: application/json")),
        "missing Content-Type: application/json: {head}"
    );
    let length_line = head
        .lines()
        .find(|line| line.to_ascii_lowercase().starts_with("content-length:"))
        .expect("a Content-Length header");
    let length = length_line
        .split_once(':')
        .expect("a header colon")
        .1
        .trim()
        .parse::<usize>()
        .expect("a numeric Content-Length");
    assert_eq!(length, body.len(), "Content-Length matches the body");
    (status, body.to_string())
}

fn try_request(addr: SocketAddr, request: &[u8]) -> std::io::Result<(u16, String)> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    stream.write_all(request)?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let text = String::from_utf8(response)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "non-UTF-8 response"))?;
    Ok(parse_response(&text))
}

fn request(addr: SocketAddr, bytes: &[u8]) -> (u16, String) {
    try_request(addr, bytes).expect("the dictation service answers")
}

fn wait_for_status(addr: SocketAddr) -> (u16, String) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match try_request(
            addr,
            b"GET /status HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nConnection: close\r\n\r\n",
        ) {
            Ok(response) => return response,
            Err(error) => {
                assert!(
                    Instant::now() < deadline,
                    "dictation service did not answer on {addr}: {error}"
                );
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn canonical_wav(pcm: &[u8]) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16_000u32.to_le_bytes());
    out.extend_from_slice(&32_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

fn infer_request(addr: SocketAddr, pcm: &[u8]) -> (u16, String) {
    let wav = canonical_wav(pcm);
    let mut raw = format!(
        "POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        wav.len()
    )
    .into_bytes();
    raw.extend_from_slice(&wav);
    request(addr, &raw)
}

fn error_code(body: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(body).expect("JSON error body");
    value["code"]
        .as_str()
        .expect("the error code is a string")
        .to_string()
}

#[test]
fn disabled_dictation_reports_unavailable_and_never_spawns_the_worker() {
    let scratch = Scratch::new("disabled");
    let bin = fake_bin(&scratch);
    let data_root = scratch.path().join("data");
    let model = write_model(&data_root);
    let model_dir = model.parent().expect("the model has a directory");
    let config = write_config(&scratch, &data_root, "");
    let addr = free_addr();
    let mut service = start_service(&config, addr, &bin);

    let (status, body) = wait_for_status(addr);
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"available":false,"backend":"cpu"}"#);
    let (status, body) = infer_request(addr, &[1, 0]);
    assert_eq!(status, 503);
    assert_eq!(error_code(&body), "dictation_unavailable");
    assert!(
        !model_dir.join("fake-worker.log").exists(),
        "a disabled service spawned the worker"
    );
    let status = service.terminate();
    assert!(status.success(), "service exit status: {status}");
}

#[test]
fn enabled_with_missing_model_reports_unavailable_and_never_spawns_the_worker() {
    let scratch = Scratch::new("missing");
    let bin = fake_bin(&scratch);
    let data_root = scratch.path().join("data");
    fs::create_dir_all(&data_root).expect("the data root is creatable");
    let config = write_config(
        &scratch,
        &data_root,
        "[dictation]\nenabled = true\nlanguage = \"en\"\ngpu = \"off\"\n",
    );
    let addr = free_addr();
    let mut service = start_service(&config, addr, &bin);

    let (status, body) = wait_for_status(addr);
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"available":false,"backend":"cpu"}"#);
    let (status, body) = infer_request(addr, &[1, 0]);
    assert_eq!(status, 503);
    assert_eq!(error_code(&body), "dictation_unavailable");
    assert!(
        !data_root.join("dictation").join("fake-worker.log").exists(),
        "a missing model spawned the worker"
    );
    let status = service.terminate();
    assert!(status.success(), "service exit status: {status}");
}

#[test]
fn enabled_with_model_spawns_one_worker_serves_the_contract_and_shuts_down_cleanly() {
    let scratch = Scratch::new("ready");
    let bin = fake_bin(&scratch);
    let data_root = scratch.path().join("data");
    let model = write_model(&data_root);
    let model_dir = model.parent().expect("the model has a directory");
    let expected_text = "hello \"world\"\nline café";
    let response_line = format!(
        "{}\n",
        serde_json::json!({ "ok": true, "text": expected_text })
    );
    fs::write(model_dir.join("fake-response"), response_line)
        .expect("the fake worker response is writable");
    let config = write_config(
        &scratch,
        &data_root,
        "[dictation]\nenabled = true\nlanguage = \"auto\"\ngpu = \"off\"\n",
    );
    let addr = free_addr();
    let mut service = start_service(&config, addr, &bin);

    let (status, body) = wait_for_status(addr);
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"available":true,"backend":"cpu"}"#);

    let bad_request = b"POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nContent-Length: 7\r\nConnection: close\r\n\r\nnot wav";
    let (status, body) = request(addr, bad_request);
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "dictation_bad_audio");
    assert!(
        !model_dir.join("fake-worker.1.pcm").exists(),
        "malformed WAV reached the worker"
    );

    let first_pcm = [0u8, 1, 0xFF, 0x7F, 0x00, 0x80];
    let (status, body) = infer_request(addr, &first_pcm);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_str(&body).expect("JSON transcript body");
    assert_eq!(value["text"], expected_text);
    assert_eq!(body, r#"{"text":"hello \"world\"\nline café"}"#);
    assert_eq!(
        fs::read(model_dir.join("fake-worker.1.pcm")).expect("request 1 PCM captured"),
        first_pcm
    );

    let second_pcm = [2u8, 0];
    let (status, body) = infer_request(addr, &second_pcm);
    assert_eq!(status, 200);
    let value: serde_json::Value = serde_json::from_str(&body).expect("JSON transcript body");
    assert_eq!(value["text"], expected_text);
    assert_eq!(
        fs::read(model_dir.join("fake-worker.2.pcm")).expect("request 2 PCM captured"),
        second_pcm
    );

    assert_eq!(
        fs::read_to_string(model_dir.join("fake-worker.args")).expect("args captured"),
        format!("args=--model {} --language auto\n", model.display())
    );
    assert_eq!(
        fs::read_to_string(model_dir.join("fake-worker.env")).expect("env captured"),
        "threads=2\nbackend=cpu\ninherited=<unset>\nhome=<unset>\n"
    );
    let log = fs::read_to_string(model_dir.join("fake-worker.log")).expect("events captured");
    for needle in ["ready=cpu", "full=6", "full=2"] {
        assert!(log.contains(needle), "missing {needle:?} in {log:?}");
    }
    assert_eq!(
        fs::read_to_string(model_dir.join("fake-worker.count")).expect("count captured"),
        "2"
    );

    let status = service.terminate();
    assert!(status.success(), "service exit status: {status}");
    let log = fs::read_to_string(model_dir.join("fake-worker.log")).expect("events captured");
    assert!(
        log.contains("shutdown"),
        "worker was not asked to shut down: {log:?}"
    );
}

#[test]
fn backend_mismatch_reports_the_compiled_backend_and_refuses_infer_without_fallback() {
    let scratch = Scratch::new("mismatch");
    let bin = fake_bin(&scratch);
    let data_root = scratch.path().join("data");
    let model = write_model(&data_root);
    let model_dir = model.parent().expect("the model has a directory");
    fs::write(model_dir.join("fake-backend"), "cpu\n").expect("the compiled backend marker");
    let config = write_config(
        &scratch,
        &data_root,
        "[dictation]\nenabled = true\nlanguage = \"en\"\ngpu = \"vulkan\"\n",
    );
    let addr = free_addr();
    let mut service = start_service(&config, addr, &bin);

    let (status, body) = wait_for_status(addr);
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"available":false,"backend":"cpu"}"#);
    let (status, body) = infer_request(addr, &[1, 0]);
    assert_eq!(status, 503);
    assert_eq!(error_code(&body), "dictation_unavailable");
    assert_eq!(
        fs::read_to_string(model_dir.join("fake-worker.env")).expect("env captured"),
        "threads=2\nbackend=vulkan\ninherited=<unset>\nhome=<unset>\n"
    );
    let log = fs::read_to_string(model_dir.join("fake-worker.log")).expect("events captured");
    assert!(
        log.contains("init-error=backend-mismatch"),
        "worker did not report mismatch: {log:?}"
    );
    assert!(
        !model_dir.join("fake-worker.1.pcm").exists(),
        "a mismatch reached inference"
    );
    let status = service.terminate();
    assert!(status.success(), "service exit status: {status}");
}

#[test]
fn inference_failure_reports_unavailable_and_never_respawns_the_worker() {
    let scratch = Scratch::new("inference-failure");
    let bin = fake_bin(&scratch);
    let data_root = scratch.path().join("data");
    let model = write_model(&data_root);
    let model_dir = model.parent().expect("the model has a directory");
    fs::write(model_dir.join("fake-fail-inference"), "1\n")
        .expect("the fake failure marker is writable");
    let config = write_config(
        &scratch,
        &data_root,
        "[dictation]\nenabled = true\nlanguage = \"en\"\ngpu = \"off\"\n",
    );
    let addr = free_addr();
    let mut service = start_service(&config, addr, &bin);

    let (status, body) = wait_for_status(addr);
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"available":true,"backend":"cpu"}"#);

    let (status, body) = infer_request(addr, &[1, 0]);
    assert_eq!(status, 500);
    assert_eq!(error_code(&body), "dictation_inference_failed");
    assert_eq!(
        fs::read_to_string(model_dir.join("fake-worker.count")).expect("count captured"),
        "1"
    );

    let (status, body) = wait_for_status(addr);
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"available":false,"backend":"cpu"}"#);
    let (status, body) = infer_request(addr, &[1, 0]);
    assert_eq!(status, 503);
    assert_eq!(error_code(&body), "dictation_unavailable");
    assert_eq!(
        fs::read_to_string(model_dir.join("fake-worker.count")).expect("count captured"),
        "1"
    );
    let log = fs::read_to_string(model_dir.join("fake-worker.log")).expect("events captured");
    assert_eq!(
        log.matches("ready=cpu").count(),
        1,
        "worker respawned after failure: {log:?}"
    );
    assert!(
        log.contains("full=2"),
        "the failed inference did not reach the worker: {log:?}"
    );

    let status = service.terminate();
    assert!(status.success(), "service exit status: {status}");
}

#[test]
fn malformed_config_is_refused_before_binding_or_spawning_the_worker() {
    let scratch = Scratch::new("bad-config");
    let bin = fake_bin(&scratch);
    let data_root = scratch.path().join("data");
    let model = write_model(&data_root);
    let model_dir = model.parent().expect("the model has a directory");
    let config = write_config(
        &scratch,
        &data_root,
        "[dictation]\nenabled = true\nmodel = \"wrong.bin\"\n",
    );
    let addr = free_addr();
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith-proxy"))
        .arg("--config")
        .arg(&config)
        .arg("dictation")
        .arg("--listen")
        .arg(addr.to_string())
        .env("PATH", bin.display().to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("holosmith-proxy runs");
    assert!(!output.status.success(), "malformed config must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("dictation.model") && stderr.contains("unknown key"),
        "unexpected config error: {stderr}"
    );
    assert!(
        !model_dir.join("fake-worker.log").exists(),
        "malformed config spawned the worker"
    );
    TcpListener::bind(addr).expect("the refused service never bound its address");
}
