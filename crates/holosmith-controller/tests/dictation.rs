//! Dictation HTTP and WebSocket surface: raw HTTP fake service, real `App`, and a hand-written WebSocket client.
//!
//! The controller's stream policy is measured over real sockets: status probing, handshake refusal order, the
//! machine-wide hold, WAV requests, sanitized partial and final frames, cancel, max hold and one in-flight inference.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use holosmith_controller::config::Config;
use holosmith_controller::dictation::{
    CLOSE_REASON_IDLE_TIMEOUT, DICTATION_SERVICE_ADDR, Dictation, DictationLimits,
    ERROR_IDLE_TIMEOUT, HttpDictation, IDLE_TIMEOUT, MAX_AUDIO_FRAME, encode_wav,
};
use holosmith_controller::http;
use holosmith_controller::http::error::{
    BAD_HANDSHAKE, BAD_HOST, BAD_ORIGIN, DICTATION_BUSY, DICTATION_UNAVAILABLE,
};
use holosmith_core::dictation::DictationGpu;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

mod support;
use support::{
    PATIENCE, PaneFrame, Response, Served, TempDir, fetch, parse, request, state, state_in,
    with_dictation,
};

const ORIGIN: &str = "http://localhost:8080";
const FRAME_BYTES: usize = 320;
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const SHORT_IDLE_TIMEOUT: Duration = Duration::from_millis(500);

fn limits() -> DictationLimits {
    DictationLimits {
        status_timeout: Duration::from_secs(2),
        infer_timeout: Duration::from_secs(5),
        max_hold: Duration::from_secs(300),
        send_timeout: Duration::from_secs(5),
        idle_timeout: IDLE_TIMEOUT,
    }
}

fn tone(amplitude: i16, frames: usize) -> Vec<u8> {
    let mut frame = [0u8; FRAME_BYTES];
    for sample in frame.as_chunks_mut::<2>().0 {
        sample.copy_from_slice(&amplitude.to_le_bytes());
    }
    let mut out = Vec::with_capacity(frames * FRAME_BYTES);
    for _ in 0..frames {
        out.extend_from_slice(&frame);
    }
    out
}

fn speech(frames: usize) -> Vec<u8> {
    tone(1000, frames)
}

fn quiet_speech(frames: usize) -> Vec<u8> {
    tone(200, frames)
}

fn silence(frames: usize) -> Vec<u8> {
    vec![0u8; frames * FRAME_BYTES]
}

#[derive(Clone)]
struct Reply {
    status: u16,
    content_type: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            content_type: "application/json".to_string(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn text(status: u16, text: &str) -> Self {
        Self::json(status, &json!({ "text": text }).to_string())
    }
}

struct InferStep {
    reply: Reply,
    gate: Option<Arc<Notify>>,
}

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

struct Shared {
    status: Mutex<Reply>,
    infer_queue: Mutex<VecDeque<InferStep>>,
    requests: Mutex<Vec<Recorded>>,
    status_calls: AtomicUsize,
    infer_calls: AtomicUsize,
    active_infer: AtomicUsize,
    max_active_infer: AtomicUsize,
    aborted_infer: AtomicUsize,
}

struct FakeDictation {
    addr: SocketAddr,
    shared: Arc<Shared>,
    accept_task: JoinHandle<()>,
}

impl Drop for FakeDictation {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

impl FakeDictation {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("an ephemeral fake service binds");
        let addr = listener.local_addr().expect("a bound address");
        let shared = Arc::new(Shared {
            status: Mutex::new(Reply::json(200, r#"{"available":true,"backend":"cpu"}"#)),
            infer_queue: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
            status_calls: AtomicUsize::new(0),
            infer_calls: AtomicUsize::new(0),
            active_infer: AtomicUsize::new(0),
            max_active_infer: AtomicUsize::new(0),
            aborted_infer: AtomicUsize::new(0),
        });
        let accept_shared = Arc::clone(&shared);
        let accept_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let shared = Arc::clone(&accept_shared);
                tokio::spawn(async move {
                    handle_connection(stream, shared).await;
                });
            }
        });
        Self {
            addr,
            shared,
            accept_task,
        }
    }

    fn set_status(&self, reply: Reply) {
        *self
            .shared
            .status
            .lock()
            .expect("the fake status lock is not poisoned") = reply;
    }

    fn script_text(&self, text: &str) {
        self.shared
            .infer_queue
            .lock()
            .expect("the fake infer lock is not poisoned")
            .push_back(InferStep {
                reply: Reply::text(200, text),
                gate: None,
            });
    }

    fn script_reply(&self, reply: Reply) {
        self.shared
            .infer_queue
            .lock()
            .expect("the fake infer lock is not poisoned")
            .push_back(InferStep { reply, gate: None });
    }

    fn script_gated_text(&self, text: &str) -> Arc<Notify> {
        let gate = Arc::new(Notify::new());
        self.shared
            .infer_queue
            .lock()
            .expect("the fake infer lock is not poisoned")
            .push_back(InferStep {
                reply: Reply::text(200, text),
                gate: Some(Arc::clone(&gate)),
            });
        gate
    }

    fn status_calls(&self) -> usize {
        self.shared.status_calls.load(Ordering::SeqCst)
    }

    fn infer_calls(&self) -> usize {
        self.shared.infer_calls.load(Ordering::SeqCst)
    }

    fn active_infer(&self) -> usize {
        self.shared.active_infer.load(Ordering::SeqCst)
    }

    fn max_active_infer(&self) -> usize {
        self.shared.max_active_infer.load(Ordering::SeqCst)
    }

    fn aborted_infer(&self) -> usize {
        self.shared.aborted_infer.load(Ordering::SeqCst)
    }

    fn requests(&self) -> Vec<Recorded> {
        self.shared
            .requests
            .lock()
            .expect("the fake requests lock is not poisoned")
            .clone()
    }

    fn infer_requests(&self) -> Vec<Recorded> {
        self.requests()
            .into_iter()
            .filter(|entry| entry.path == "/infer")
            .collect()
    }
}

async fn handle_connection(mut stream: TcpStream, shared: Arc<Shared>) {
    let Some(record) = read_request(&mut stream).await else {
        return;
    };
    shared
        .requests
        .lock()
        .expect("the fake requests lock is not poisoned")
        .push(record.clone());
    match record.path.as_str() {
        "/status" => {
            shared.status_calls.fetch_add(1, Ordering::SeqCst);
            let reply = shared
                .status
                .lock()
                .expect("the fake status lock is not poisoned")
                .clone();
            send_reply(&mut stream, &reply).await;
        }
        "/infer" => {
            shared.infer_calls.fetch_add(1, Ordering::SeqCst);
            let active = shared.active_infer.fetch_add(1, Ordering::SeqCst) + 1;
            shared.max_active_infer.fetch_max(active, Ordering::SeqCst);
            let step = shared
                .infer_queue
                .lock()
                .expect("the fake infer lock is not poisoned")
                .pop_front();
            let reply = if let Some(step) = step {
                if let Some(gate) = step.gate {
                    let mut probe = [0u8; 1];
                    tokio::select! {
                        _ = gate.notified() => {}
                        _ = stream.read(&mut probe) => {
                            shared.active_infer.fetch_sub(1, Ordering::SeqCst);
                            shared.aborted_infer.fetch_add(1, Ordering::SeqCst);
                            return;
                        }
                    }
                }
                step.reply
            } else {
                Reply::json(
                    500,
                    r#"{"code":"dictation_inference_failed","message":"unscripted"}"#,
                )
            };
            send_reply(&mut stream, &reply).await;
            shared.active_infer.fetch_sub(1, Ordering::SeqCst);
        }
        _ => {
            let reply = Reply::json(404, r#"{"code":"not_found","message":"no"}"#);
            send_reply(&mut stream, &reply).await;
        }
    }
}

async fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    let mut raw = Vec::new();
    let mut split = None;
    let mut wanted = 0usize;
    loop {
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..read]);
        if split.is_none() {
            split = raw.windows(4).position(|window| window == b"\r\n\r\n");
            if let Some(end) = split {
                let head = String::from_utf8_lossy(&raw[..end]);
                wanted = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
            }
        }
        if let Some(end) = split
            && raw.len() >= end + 4 + wanted
        {
            let body = raw[end + 4..end + 4 + wanted].to_vec();
            let head = String::from_utf8_lossy(&raw[..end]).to_string();
            let mut lines = head.split("\r\n");
            let mut first = lines.next()?.split_whitespace();
            let method = first.next()?.to_string();
            let path = first.next()?.to_string();
            let headers = lines
                .filter_map(|line| line.split_once(':'))
                .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
                .collect();
            return Some(Recorded {
                method,
                path,
                headers,
                body,
            });
        }
    }
}

async fn send_reply(stream: &mut TcpStream, reply: &Reply) {
    let head = format!(
        "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reply.status,
        reply.content_type,
        reply.body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&reply.body).await;
    let _ = stream.shutdown().await;
}

async fn start(
    label: &str,
    enabled: bool,
    gpu: DictationGpu,
    limits: DictationLimits,
) -> (TempDir, FakeDictation, Served) {
    let dir = TempDir::new(label);
    let fake = FakeDictation::start().await;
    let config = Config {
        data_root: dir.path().join("data"),
        projects_root: dir.path().join("projects"),
        dictation: holosmith_controller::config::Dictation {
            enabled,
            gpu,
            ..Default::default()
        },
        ..Config::default()
    };
    let state = state_in(&dir, config);
    let service = Arc::new(HttpDictation::new(
        fake.addr,
        limits.status_timeout,
        limits.infer_timeout,
    ));
    let dictation = Dictation::with_service(&state.config, service, limits);
    let state = with_dictation(state, dictation);
    let served = Served::start(http::router(state), Duration::from_secs(10)).await;
    (dir, fake, served)
}

fn assert_envelope(response: &Response, status: u16, code: &str) {
    assert_eq!(response.status, status, "{}", response.body);
    assert_eq!(
        response.header("content-type"),
        Some("application/json"),
        "{}",
        response.body
    );
    let body: Value = serde_json::from_str(&response.body).expect("an envelope is JSON");
    assert_eq!(body["code"], code, "{}", response.body);
}

async fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

struct Ws {
    socket: TcpStream,
    pending: Vec<u8>,
}

impl Ws {
    async fn connect(addr: SocketAddr, origin: Option<&str>) -> Result<Self, Response> {
        let mut socket = TcpStream::connect(addr).await.expect("the server accepts");
        let mut request = format!(
            "GET /api/dictation/stream HTTP/1.1\r\nHost: 127.0.0.1\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {KEY}\r\n\
             Sec-WebSocket-Version: 13\r\n"
        );
        if let Some(origin) = origin {
            request.push_str(&format!("Origin: {origin}\r\n"));
        }
        request.push_str("\r\n");
        socket
            .write_all(request.as_bytes())
            .await
            .expect("the handshake is written");
        let mut head = Vec::new();
        let mut chunk = [0u8; 1024];
        let split = loop {
            if let Some(end) = head.windows(4).position(|window| window == b"\r\n\r\n") {
                break end;
            }
            let read = tokio::time::timeout(PATIENCE, socket.read(&mut chunk))
                .await
                .expect("the answer starts within the deadline")
                .expect("the answer is readable");
            assert!(read > 0, "the server closed before answering");
            head.extend_from_slice(&chunk[..read]);
        };
        let mut answer = parse(&head[..split + 4]);
        let pending = head.split_off(split + 4);
        if answer.status == 101 {
            return Ok(Self { socket, pending });
        }
        let wanted = answer
            .header("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = pending;
        while body.len() < wanted {
            let read = tokio::time::timeout(PATIENCE, socket.read(&mut chunk))
                .await
                .expect("the body arrives within the deadline")
                .expect("the body is readable");
            assert!(read > 0, "the server closed before the body was whole");
            body.extend_from_slice(&chunk[..read]);
        }
        body.truncate(wanted);
        answer.body = String::from_utf8_lossy(&body).into_owned();
        answer.bytes = body;
        Err(answer)
    }

    async fn write_binary(&mut self, bytes: &[u8]) {
        self.send(0x2, bytes).await;
    }

    async fn write_text(&mut self, text: &str) {
        self.send(0x1, text.as_bytes()).await;
    }

    async fn write_ping(&mut self, payload: &[u8]) {
        self.send(0x9, payload).await;
    }

    async fn write_pong(&mut self, payload: &[u8]) {
        self.send(0xa, payload).await;
    }

    async fn send(&mut self, opcode: u8, payload: &[u8]) {
        const MASK: [u8; 4] = [0x37, 0xfa, 0x21, 0x3d];
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        match payload.len() {
            len if len < 126 => frame.push(0x80 | len as u8),
            len if len <= u16::MAX as usize => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(len as u16).to_be_bytes());
            }
            len => {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&(len as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(&MASK);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ MASK[index % 4]),
        );
        self.socket
            .write_all(&frame)
            .await
            .expect("the frame is written");
    }

    async fn next(&mut self, bound: Duration) -> Option<PaneFrame> {
        let deadline = Instant::now() + bound;
        loop {
            if let Some(frame) = self.take() {
                return Some(frame);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "no frame arrived within {bound:?}");
            let mut chunk = [0u8; 4096];
            match tokio::time::timeout(remaining, self.socket.read(&mut chunk)).await {
                Err(_) => panic!("no frame arrived within {bound:?}"),
                Ok(Ok(0)) => {
                    assert!(
                        self.pending.is_empty(),
                        "the connection ended mid-frame: {:?}",
                        self.pending
                    );
                    return None;
                }
                Ok(Ok(read)) => self.pending.extend_from_slice(&chunk[..read]),
                Ok(Err(error)) => panic!("the socket could not be read: {error}"),
            }
        }
    }

    fn take(&mut self) -> Option<PaneFrame> {
        let head = *self.pending.first()?;
        let length = *self.pending.get(1)?;
        assert_eq!(length & 0x80, 0, "a server frame is unmasked");
        let (length, skip) = match length & 0x7f {
            126 => {
                let bytes = self.pending.get(2..4)?;
                (u16::from_be_bytes([bytes[0], bytes[1]]) as usize, 2)
            }
            127 => {
                let bytes = self.pending.get(2..10)?;
                let mut wide = [0u8; 8];
                wide.copy_from_slice(bytes);
                (u64::from_be_bytes(wide) as usize, 8)
            }
            short => (short as usize, 0),
        };
        let end = 2 + skip + length;
        if self.pending.len() < end {
            return None;
        }
        let payload: Vec<u8> = self.pending.drain(..end).skip(2 + skip).collect();
        Some(match head & 0x0f {
            0x1 => PaneFrame::Text(String::from_utf8(payload).expect("a text frame is UTF-8")),
            0x2 => PaneFrame::Binary(payload),
            0x8 => {
                let code = payload
                    .get(..2)
                    .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]));
                let reason = payload
                    .get(2..)
                    .map(|text| String::from_utf8_lossy(text).into_owned())
                    .unwrap_or_default();
                PaneFrame::Close { code, reason }
            }
            0x9 => PaneFrame::Ping(payload),
            0xa => PaneFrame::Pong(payload),
            other => panic!("unexpected opcode {other}"),
        })
    }

    async fn next_text(&mut self, bound: Duration) -> String {
        match self.next(bound).await.expect("a frame arrives") {
            PaneFrame::Text(text) => text,
            other => panic!("expected a text frame, got {other:?}"),
        }
    }

    async fn next_close(&mut self, bound: Duration) -> (Option<u16>, String) {
        match self.next(bound).await.expect("a close frame arrives") {
            PaneFrame::Close { code, reason } => (code, reason),
            other => panic!("expected a close frame, got {other:?}"),
        }
    }

    /// Shut the write half without a stop frame, then read until the server ends the connection.
    async fn cancel_without_stop(mut self) -> Vec<u8> {
        self.socket
            .shutdown()
            .await
            .expect("the write half shuts down");
        let mut rest = self.pending;
        let mut chunk = [0u8; 4096];
        loop {
            match tokio::time::timeout(PATIENCE, self.socket.read(&mut chunk)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(read)) => rest.extend_from_slice(&chunk[..read]),
                Ok(Err(_)) => break,
            }
        }
        rest
    }

    async fn ended(&mut self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        loop {
            if let Some(frame) = self.take() {
                if matches!(frame, PaneFrame::Close { .. }) {
                    return true;
                }
                continue;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let mut chunk = [0u8; 4096];
            match tokio::time::timeout(remaining, self.socket.read(&mut chunk)).await {
                Ok(Ok(0)) | Ok(Err(_)) => return self.pending.is_empty(),
                Ok(Ok(read)) => self.pending.extend_from_slice(&chunk[..read]),
                Err(_) => return false,
            }
        }
    }
}

async fn open_when_free(addr: SocketAddr) -> Ws {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match Ws::connect(addr, Some(ORIGIN)).await {
            Ok(ws) => return ws,
            Err(response) if response.status == 409 => {
                assert!(
                    Instant::now() < deadline,
                    "the hold was not released: {}",
                    response.body
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(response) => panic!("unexpected refusal {}: {}", response.status, response.body),
        }
    }
}

fn assert_wav_request(record: &Recorded, expected_pcm: &[u8]) {
    assert_eq!(record.method, "POST");
    assert_eq!(record.path, "/infer");
    assert_eq!(record.header("host"), Some("127.0.0.1:8091"));
    assert_eq!(record.header("content-type"), Some("audio/wav"));
    assert_eq!(
        record.header("content-length"),
        Some((44 + expected_pcm.len()).to_string().as_str())
    );
    let body = &record.body;
    assert_eq!(body.len(), 44 + expected_pcm.len());
    assert_eq!(&body[..4], b"RIFF");
    assert_eq!(
        u32::from_le_bytes(body[4..8].try_into().expect("riff size")),
        36 + expected_pcm.len() as u32
    );
    assert_eq!(&body[8..12], b"WAVE");
    assert_eq!(&body[12..16], b"fmt ");
    assert_eq!(
        u32::from_le_bytes(body[16..20].try_into().expect("fmt size")),
        16
    );
    assert_eq!(
        u16::from_le_bytes(body[20..22].try_into().expect("format")),
        1
    );
    assert_eq!(
        u16::from_le_bytes(body[22..24].try_into().expect("channels")),
        1
    );
    assert_eq!(
        u32::from_le_bytes(body[24..28].try_into().expect("rate")),
        16_000
    );
    assert_eq!(
        u32::from_le_bytes(body[28..32].try_into().expect("byte rate")),
        32_000
    );
    assert_eq!(
        u16::from_le_bytes(body[32..34].try_into().expect("align")),
        2
    );
    assert_eq!(
        u16::from_le_bytes(body[34..36].try_into().expect("bits")),
        16
    );
    assert_eq!(&body[36..40], b"data");
    assert_eq!(
        u32::from_le_bytes(body[40..44].try_into().expect("data size")),
        expected_pcm.len() as u32
    );
    assert_eq!(&body[44..], expected_pcm);
    assert_eq!(encode_wav(expected_pcm), body.as_slice());
}

#[tokio::test]
async fn status_route_reports_availability_backend_and_expected_fallbacks() {
    let (_dir, fake, served) = start("dictation-status", true, DictationGpu::Off, limits()).await;
    let response = fetch(served.addr, "/api/dictation").await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.body, r#"{"available":true,"backend":"cpu"}"#);
    assert_eq!(fake.status_calls(), 1, "one fresh probe per request");
    let response = fetch(served.addr, "/api/dictation").await;
    assert_eq!(response.body, r#"{"available":true,"backend":"cpu"}"#);
    assert_eq!(fake.status_calls(), 2, "no cached status between requests");

    // Backend mismatch keeps the service's actual backend and forces unavailable.
    fake.set_status(Reply::json(200, r#"{"available":true,"backend":"vulkan"}"#));
    let response = fetch(served.addr, "/api/dictation").await;
    assert_eq!(response.body, r#"{"available":false,"backend":"vulkan"}"#);

    // Malformed, extra-key and service failure all fall back to the configured expected backend.
    for body in [
        r#"{"available":true,"backend":"cpu","extra":1}"#,
        r#"{"available":true,"backend":"metal"}"#,
        "not json",
    ] {
        fake.set_status(Reply::json(200, body));
        let response = fetch(served.addr, "/api/dictation").await;
        assert_eq!(
            response.body, r#"{"available":false,"backend":"cpu"}"#,
            "{body}"
        );
    }
    fake.set_status(Reply::json(
        503,
        r#"{"code":"dictation_unavailable","message":"x"}"#,
    ));
    let response = fetch(served.addr, "/api/dictation").await;
    assert_eq!(response.body, r#"{"available":false,"backend":"cpu"}"#);

    // The guards still apply.
    let calls = fake.status_calls();
    let response = request(
        served.addr,
        "GET /api/dictation HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_envelope(&response, 403, BAD_HOST);
    assert_eq!(fake.status_calls(), calls);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn disabled_status_uses_the_configured_backend_without_probing() {
    let (_dir, fake, served) = start(
        "dictation-status-disabled",
        false,
        DictationGpu::Vulkan,
        limits(),
    )
    .await;
    let response = fetch(served.addr, "/api/dictation").await;
    assert_eq!(response.status, 200);
    assert_eq!(response.body, r#"{"available":false,"backend":"vulkan"}"#);
    assert_eq!(fake.status_calls(), 0);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn stream_handshake_refusal_order_and_codes() {
    let (_dir, fake, served) =
        start("dictation-handshake", true, DictationGpu::Off, limits()).await;

    // Non-handshake GET is bad_handshake before any Origin or service check.
    let response = fetch(served.addr, "/api/dictation/stream").await;
    assert_envelope(&response, 400, BAD_HANDSHAKE);
    assert_eq!(fake.status_calls(), 0);

    // Valid upgrade with wrong or missing Origin is bad_origin, no service call.
    let response = Ws::connect(served.addr, Some("http://elsewhere.example"))
        .await
        .err()
        .expect("wrong origin refused");
    assert_envelope(&response, 403, BAD_ORIGIN);
    assert_eq!(fake.status_calls(), 0);
    let response = Ws::connect(served.addr, None)
        .await
        .err()
        .expect("missing origin refused");
    assert_envelope(&response, 403, BAD_ORIGIN);
    assert_eq!(fake.status_calls(), 0);

    // Service unavailable refuses before acquiring a hold.
    fake.set_status(Reply::json(200, r#"{"available":false,"backend":"cpu"}"#));
    let response = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .err()
        .expect("unavailable refused");
    assert_envelope(&response, 503, DICTATION_UNAVAILABLE);
    assert_eq!(fake.status_calls(), 1);

    // Backend mismatch also refuses unavailable.
    fake.set_status(Reply::json(200, r#"{"available":true,"backend":"vulkan"}"#));
    let response = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .err()
        .expect("mismatch refused");
    assert_envelope(&response, 503, DICTATION_UNAVAILABLE);

    // A valid stream opens after the service becomes available.
    fake.set_status(Reply::json(200, r#"{"available":true,"backend":"cpu"}"#));
    let ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("a valid handshake upgrades");
    drop(ws);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn stream_handshake_disabled_refuses_unavailable_without_probing() {
    let (_dir, fake, served) = start(
        "dictation-handshake-disabled",
        false,
        DictationGpu::Off,
        limits(),
    )
    .await;
    let response = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .err()
        .expect("disabled refused");
    assert_envelope(&response, 503, DICTATION_UNAVAILABLE);
    assert_eq!(fake.status_calls(), 0);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn one_machine_wide_hold_refuses_a_second_stream_and_releases_on_stop() {
    let (_dir, _fake, served) = start("dictation-busy", true, DictationGpu::Off, limits()).await;
    let mut first = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("first stream opens");
    let response = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .err()
        .expect("second stream is busy");
    assert_envelope(&response, 409, DICTATION_BUSY);

    // No-speech stop sends an empty final and normal close, then the hold is free.
    first.write_text(r#"{"kind":"stop"}"#).await;
    assert_eq!(first.next_text(PATIENCE).await, r#"{"final":""}"#);
    let (code, reason) = first.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");
    let _second = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn happy_path_sanitizes_partials_final_wav_and_close_reason() {
    let (_dir, fake, served) = start("dictation-happy", true, DictationGpu::Off, limits()).await;
    fake.script_text("  hello\nwo\u{200B}rld\t");
    fake.script_text("hello world again");
    fake.script_text("  Hello\nfinal\u{00AD} text\t");

    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    let first_pcm = speech(60);
    ws.write_binary(&first_pcm).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"partial":"hello world"}"#);
    let second_pcm = speech(100);
    ws.write_binary(&second_pcm).await;
    assert_eq!(
        ws.next_text(PATIENCE).await,
        r#"{"partial":"hello world again"}"#
    );
    ws.write_text(r#"{"kind":"stop"}"#).await;
    assert_eq!(
        ws.next_text(PATIENCE).await,
        r#"{"final":"Hello final text"}"#
    );
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");

    let requests = fake.infer_requests();
    assert_eq!(requests.len(), 3);
    let mut all = first_pcm.clone();
    all.extend_from_slice(&second_pcm);
    assert_wav_request(&requests[0], &first_pcm);
    assert_wav_request(&requests[1], &all);
    assert_wav_request(&requests[2], &all);
    assert_eq!(fake.max_active_infer(), 1);
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn no_audio_stop_makes_no_infer_request_and_one_empty_final() {
    let (_dir, fake, served) = start("dictation-empty", true, DictationGpu::Off, limits()).await;
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_text(r#"{"kind":"stop"}"#).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"final":""}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");
    assert_eq!(fake.infer_calls(), 0);
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn short_trailing_speech_is_finalized_on_stop() {
    let (_dir, fake, served) = start("dictation-short", true, DictationGpu::Off, limits()).await;
    fake.script_text("short");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    let pcm = speech(10);
    ws.write_binary(&pcm).await;
    ws.write_text(r#"{"kind":"stop"}"#).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"final":"short"}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");
    let requests = fake.infer_requests();
    assert_eq!(requests.len(), 1);
    assert_wav_request(&requests[0], &pcm);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn vad_auto_split_accumulates_segments_in_order() {
    let (_dir, fake, served) = start("dictation-split", true, DictationGpu::Off, limits()).await;
    fake.script_text("first part");
    fake.script_text("second part");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");

    let mut first = speech(20);
    first.extend_from_slice(&silence(35));
    ws.write_binary(&first).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"partial":"first part"}"#);

    ws.write_binary(&speech(50)).await;
    ws.write_text(r#"{"kind":"stop"}"#).await;
    assert_eq!(
        ws.next_text(PATIENCE).await,
        r#"{"final":"first part second part"}"#
    );
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");
    assert_eq!(fake.infer_calls(), 2);
    let requests = fake.infer_requests();
    assert_eq!(requests.len(), 2);
    assert_wav_request(&requests[0], &first);
    assert_wav_request(&requests[1], &speech(50));
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn cancel_on_socket_close_discards_without_final_and_releases_the_hold() {
    let (_dir, fake, served) = start("dictation-cancel", true, DictationGpu::Off, limits()).await;
    let gate = fake.script_gated_text("late");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_binary(&speech(60)).await;
    wait_until("the infer request reached the fake", || {
        fake.infer_calls() == 1
    })
    .await;
    wait_until("the fake infer is in flight", || fake.active_infer() == 1).await;
    let rest = ws.cancel_without_stop().await;
    assert!(rest.is_empty(), "cancel must send no final frame: {rest:?}");
    wait_until(
        "the aborted infer connection closed while the gate is still held",
        || fake.aborted_infer() == 1,
    )
    .await;
    assert_eq!(
        fake.active_infer(),
        0,
        "the aborted request is no longer active before the gate is released"
    );
    gate.notify_one();
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn max_hold_finalizes_closes_with_reason_and_releases_the_hold() {
    let mut short = limits();
    short.max_hold = Duration::from_millis(400);
    let (_dir, fake, served) = start("dictation-max", true, DictationGpu::Off, short).await;
    fake.script_text("maxed");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_binary(&speech(10)).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"final":"maxed"}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation maximum hold reached");
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn only_one_inference_is_in_flight_and_stale_partial_is_discarded() {
    let (_dir, fake, served) = start("dictation-inflight", true, DictationGpu::Off, limits()).await;
    let gate = fake.script_gated_text("stale");
    fake.script_text("whole");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_binary(&speech(60)).await;
    wait_until("the first infer reached the fake", || {
        fake.infer_calls() == 1
    })
    .await;
    wait_until("the gated infer is in flight", || fake.active_infer() == 1).await;

    // Closing the segment while the partial is in flight queues a final; no second request is sent yet.
    let mut closing = speech(10);
    closing.extend_from_slice(&silence(35));
    ws.write_binary(&closing).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.infer_calls(), 1, "only one inference may be in flight");
    assert_eq!(fake.active_infer(), 1);

    gate.notify_one();
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"partial":"whole"}"#);
    ws.write_text(r#"{"kind":"stop"}"#).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"final":"whole"}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");
    assert_eq!(fake.infer_calls(), 2);
    assert_eq!(fake.max_active_infer(), 1);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn idle_open_socket_times_out_releases_hold_and_refuses_second_stream_until_then() {
    let mut short = limits();
    short.idle_timeout = SHORT_IDLE_TIMEOUT;
    let (_dir, _fake, served) = start("dictation-idle-open", true, DictationGpu::Off, short).await;
    let started = Instant::now();
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    let response = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .err()
        .expect("second stream is busy before the timeout");
    assert_envelope(&response, 409, DICTATION_BUSY);
    assert_eq!(
        ws.next_text(PATIENCE).await,
        format!(r#"{{"error":"{ERROR_IDLE_TIMEOUT}"}}"#)
    );
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1011));
    assert_eq!(reason, CLOSE_REASON_IDLE_TIMEOUT);
    assert!(started.elapsed() >= short.idle_timeout);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "idle timeout releases promptly: {:?}",
        started.elapsed()
    );
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn binary_audio_resets_the_idle_timer_while_sent() {
    let mut short = limits();
    short.idle_timeout = SHORT_IDLE_TIMEOUT;
    let (_dir, _fake, served) = start("dictation-idle-audio", true, DictationGpu::Off, short).await;
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    let interval = SHORT_IDLE_TIMEOUT / 5;
    let audio_started = Instant::now();
    for _ in 0..12 {
        tokio::time::sleep(interval).await;
        ws.write_binary(&speech(1)).await;
    }
    assert!(
        audio_started.elapsed() >= SHORT_IDLE_TIMEOUT * 2,
        "audio keeps the stream alive past the idle timeout: {:?}",
        audio_started.elapsed()
    );
    assert!(
        !ws.ended(interval).await,
        "the stream stays open while audio keeps arriving"
    );
    // Once audio stops the idle timer fires and releases the hold.
    assert_eq!(
        ws.next_text(PATIENCE).await,
        format!(r#"{{"error":"{ERROR_IDLE_TIMEOUT}"}}"#)
    );
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1011));
    assert_eq!(reason, CLOSE_REASON_IDLE_TIMEOUT);
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn ping_and_pong_reset_the_idle_timer_while_sent() {
    let mut short = limits();
    short.idle_timeout = SHORT_IDLE_TIMEOUT;
    let (_dir, _fake, served) = start("dictation-idle-ping", true, DictationGpu::Off, short).await;
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    let interval = SHORT_IDLE_TIMEOUT / 5;
    let pings_started = Instant::now();
    for _ in 0..12 {
        tokio::time::sleep(interval).await;
        ws.write_ping(b"p").await;
        match ws.next(PATIENCE).await.expect("the server answers a ping") {
            PaneFrame::Pong(payload) => assert_eq!(payload.as_slice(), b"p"),
            other => panic!("expected a pong, got {other:?}"),
        }
    }
    assert!(
        pings_started.elapsed() >= SHORT_IDLE_TIMEOUT * 2,
        "pings keep the stream alive past the idle timeout: {:?}",
        pings_started.elapsed()
    );
    let pongs_started = Instant::now();
    for _ in 0..12 {
        tokio::time::sleep(interval).await;
        ws.write_pong(b"p").await;
    }
    assert!(
        pongs_started.elapsed() >= SHORT_IDLE_TIMEOUT * 2,
        "pongs keep the stream alive past the idle timeout: {:?}",
        pongs_started.elapsed()
    );
    // The connection is still live after the pong phase.
    ws.write_ping(b"alive").await;
    match ws.next(PATIENCE).await.expect("the server answers a ping") {
        PaneFrame::Pong(payload) => assert_eq!(payload.as_slice(), b"alive"),
        other => panic!("expected a pong, got {other:?}"),
    }
    // Once traffic stops the idle timer fires and releases the hold.
    assert_eq!(
        ws.next_text(PATIENCE).await,
        format!(r#"{{"error":"{ERROR_IDLE_TIMEOUT}"}}"#)
    );
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1011));
    assert_eq!(reason, CLOSE_REASON_IDLE_TIMEOUT);
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn idle_timeout_does_not_abort_a_stopping_final_inference() {
    let mut short = limits();
    short.idle_timeout = SHORT_IDLE_TIMEOUT;
    short.infer_timeout = Duration::from_secs(5);
    let (_dir, fake, served) =
        start("dictation-idle-stopping", true, DictationGpu::Off, short).await;
    let gate = fake.script_gated_text("kept");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_binary(&speech(10)).await;
    ws.write_text(r#"{"kind":"stop"}"#).await;
    wait_until("the final infer reached the fake", || {
        fake.infer_calls() == 1
    })
    .await;
    wait_until("the gated final infer is in flight", || {
        fake.active_infer() == 1
    })
    .await;
    tokio::time::sleep(SHORT_IDLE_TIMEOUT * 2).await;
    let response = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .err()
        .expect("the hold stays held while stopping");
    assert_envelope(&response, 409, DICTATION_BUSY);
    assert_eq!(fake.active_infer(), 1);
    assert_eq!(fake.aborted_infer(), 0);
    gate.notify_one();
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"final":"kept"}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn idle_timeout_aborts_in_flight_partial_and_releases_the_hold() {
    let mut short = limits();
    short.idle_timeout = SHORT_IDLE_TIMEOUT;
    short.infer_timeout = Duration::from_secs(5);
    let (_dir, fake, served) =
        start("dictation-idle-inflight", true, DictationGpu::Off, short).await;
    let gate = fake.script_gated_text("late");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_binary(&speech(60)).await;
    wait_until("the partial infer reached the fake", || {
        fake.infer_calls() == 1
    })
    .await;
    wait_until("the gated partial infer is in flight", || {
        fake.active_infer() == 1
    })
    .await;
    assert_eq!(
        ws.next_text(PATIENCE).await,
        format!(r#"{{"error":"{ERROR_IDLE_TIMEOUT}"}}"#)
    );
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1011));
    assert_eq!(reason, CLOSE_REASON_IDLE_TIMEOUT);
    wait_until("the aborted partial connection closed", || {
        fake.aborted_infer() == 1
    })
    .await;
    assert_eq!(fake.active_infer(), 0);
    gate.notify_one();
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn quiet_speech_produces_partial_and_final() {
    let (_dir, fake, served) = start("dictation-quiet", true, DictationGpu::Off, limits()).await;
    fake.script_text("quiet");
    fake.script_text("quiet");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    let pcm = quiet_speech(60);
    ws.write_binary(&pcm).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"partial":"quiet"}"#);
    ws.write_text(r#"{"kind":"stop"}"#).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"final":"quiet"}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1000));
    assert_eq!(reason, "dictation stopped");
    let requests = fake.infer_requests();
    assert_eq!(requests.len(), 2);
    assert_wav_request(&requests[0], &pcm);
    assert_wav_request(&requests[1], &pcm);
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn service_failure_emits_static_error_token_close_and_no_final() {
    for (reply, token, reason) in [
        (
            Reply::json(
                500,
                r#"{"code":"dictation_inference_failed","message":"secret text"}"#,
            ),
            "failed",
            "dictation service failed",
        ),
        (
            Reply::json(
                503,
                r#"{"code":"dictation_unavailable","message":"secret text"}"#,
            ),
            "unavailable",
            "dictation service unavailable",
        ),
        (
            Reply::json(200, r#"{"text":"x","extra":1}"#),
            "failed",
            "dictation service failed",
        ),
    ] {
        let label = format!("dictation-failure-{token}-{}", reason.len());
        let (_dir, fake, served) = start(&label, true, DictationGpu::Off, limits()).await;
        fake.script_reply(reply);
        let mut ws = Ws::connect(served.addr, Some(ORIGIN))
            .await
            .expect("stream opens");
        ws.write_binary(&speech(60)).await;
        assert_eq!(
            ws.next_text(PATIENCE).await,
            format!(r#"{{"error":"{token}"}}"#)
        );
        let (code, got_reason) = ws.next_close(PATIENCE).await;
        assert_eq!(code, Some(1011));
        assert_eq!(got_reason, reason);
        let _next = open_when_free(served.addr).await;
        served.finish().await.expect("a clean shutdown");
    }
}

#[tokio::test]
async fn service_failure_on_final_inference_emits_error_close_and_no_final() {
    for (reply, token, reason) in [
        (
            Reply::json(
                500,
                r#"{"code":"dictation_inference_failed","message":"secret text"}"#,
            ),
            "failed",
            "dictation service failed",
        ),
        (
            Reply::json(
                503,
                r#"{"code":"dictation_unavailable","message":"secret text"}"#,
            ),
            "unavailable",
            "dictation service unavailable",
        ),
    ] {
        let label = format!("dictation-final-failure-{token}");
        let (_dir, fake, served) = start(&label, true, DictationGpu::Off, limits()).await;
        fake.script_reply(reply);
        let mut ws = Ws::connect(served.addr, Some(ORIGIN))
            .await
            .expect("stream opens");
        ws.write_binary(&speech(10)).await;
        ws.write_text(r#"{"kind":"stop"}"#).await;
        assert_eq!(
            ws.next_text(PATIENCE).await,
            format!(r#"{{"error":"{token}"}}"#)
        );
        let (code, got_reason) = ws.next_close(PATIENCE).await;
        assert_eq!(code, Some(1011));
        assert_eq!(got_reason, reason);
        assert_eq!(fake.infer_calls(), 1);
        let _next = open_when_free(served.addr).await;
        served.finish().await.expect("a clean shutdown");
    }
}

#[tokio::test]
async fn inference_timeout_maps_to_unavailable() {
    let mut short = limits();
    short.infer_timeout = Duration::from_millis(100);
    let (_dir, fake, served) = start("dictation-timeout", true, DictationGpu::Off, short).await;
    let gate = fake.script_gated_text("late");
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_binary(&speech(60)).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"error":"unavailable"}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1011));
    assert_eq!(reason, "dictation service unavailable");
    gate.notify_one();
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn invalid_text_frame_errors_1003_and_releases_the_hold() {
    let (_dir, fake, served) =
        start("dictation-invalid-frame", true, DictationGpu::Off, limits()).await;
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_text(r#"{"kind":"stop","x":1}"#).await;
    assert_eq!(ws.next_text(PATIENCE).await, r#"{"error":"invalid_frame"}"#);
    let (code, reason) = ws.next_close(PATIENCE).await;
    assert_eq!(code, Some(1003));
    assert_eq!(reason, "invalid dictation frame");
    assert_eq!(fake.infer_calls(), 0);
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn oversize_binary_message_ends_the_stream_and_releases_the_hold() {
    let (_dir, _fake, served) =
        start("dictation-oversize", true, DictationGpu::Off, limits()).await;
    let mut ws = Ws::connect(served.addr, Some(ORIGIN))
        .await
        .expect("stream opens");
    ws.write_binary(&vec![0u8; MAX_AUDIO_FRAME + 1]).await;
    assert!(
        ws.ended(PATIENCE).await,
        "an oversize message must end the stream"
    );
    let _next = open_when_free(served.addr).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn dictation_routes_are_read_only_in_the_manifest() {
    let app = http::App::new(
        http::router(state()),
        http::Guards::from_config(&Config::default()),
    );
    for path in ["/api/dictation", "/api/dictation/stream"] {
        let entry = app
            .manifest()
            .iter()
            .find(|entry| entry.path == path)
            .expect("the route is in the manifest");
        assert_eq!(entry.method, axum::http::Method::GET, "{path}");
        assert_eq!(entry.kind, http::RouteKind::ReadOnly, "{path}");
    }
}

#[test]
fn service_address_is_the_fixed_loopback_port() {
    assert_eq!(DICTATION_SERVICE_ADDR.ip().to_string(), "127.0.0.1");
    assert_eq!(DICTATION_SERVICE_ADDR.port(), 8091);
}
