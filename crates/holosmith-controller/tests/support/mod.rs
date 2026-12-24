#![allow(dead_code)]
//! The harness every socket-level test shares: a real `App` on an ephemeral port, raw HTTP/1.1
//! over a socket, and the parsing a test needs to read the answer.
//!
//! The module is compiled into each test binary separately, so the helpers one binary does not
//! use are dead there; the `allow` above is what keeps `clippy -D warnings` a gate.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use holosmith_controller::backend::{Backends, StubBackend};
use holosmith_controller::clock;
use holosmith_controller::config::Config;
use holosmith_controller::dictation::Dictation;
use holosmith_controller::drain::Control;
use holosmith_controller::git::merge::Merges;
use holosmith_controller::http::{App, AppState, Guards, RequestCounter, Routes};
use holosmith_controller::preflight;
use holosmith_controller::retrospect::Retrospective;
use holosmith_controller::runtime::{Backend, Runtime};
use holosmith_controller::serve::{self, ServeOptions};
use holosmith_controller::state::db::{self, Database, OpenOptions};
use holosmith_controller::state::events::{self, EventWriter, StreamRegistry, WriterOptions};
use holosmith_controller::state::recording::{self, Recording, RecordingOptions};
use holosmith_controller::update::Update;
use holosmith_controller::version::VersionInfo;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// A directory that removes itself, so the tests leave nothing in `/tmp`.
///
/// The one copy every socket-level and database test shares. The label
/// names the test and the process id is what makes two concurrent runs safe: without it, two
/// `cargo test` invocations — or two binaries that use the same label — would `remove_dir_all`
/// each other's live directories and open database. Nothing asserts the prefix, and `new` clears
/// a directory before using it, so a name it reuses is never stale.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(label: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("holosmith-test-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp directory is creatable");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    pub fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.file(name);
        std::fs::write(&path, contents).expect("the temp file is writable");
        path
    }

    pub fn database(&self) -> PathBuf {
        self.file(db::DATABASE_FILE)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Open `dir`'s database, the one opener the tests share.
pub fn open(dir: &TempDir) -> Database {
    Database::open(&dir.database(), OpenOptions::default(), clock::unix_now())
        .expect("a fresh database opens")
}

/// A state for the control listener's own route table: the default config, the stub backend and
/// one process-wide database.
///
/// The database is opened exactly once because every route in the shared state borrows the one
/// connection. Its directory is held for the process lifetime, because a live connection must not
/// have its file unlinked, and its name carries the process id, so two concurrent runs never share
/// it. Tests that use this state never write.
pub fn state() -> AppState {
    type Shared = (
        TempDir,
        Config,
        Arc<Mutex<Database>>,
        EventWriter,
        Recording,
    );
    static SHARED: OnceLock<Shared> = OnceLock::new();
    let (_dir, config, database, events, recording) = SHARED.get_or_init(|| {
        let dir = TempDir::new("shared");
        let config = Config {
            data_root: dir.path().join("data"),
            projects_root: dir.path().join("projects"),
            ..Config::default()
        };
        let database = Arc::new(Mutex::new(open(&dir)));
        let events = writer_handle(Arc::clone(&database));
        let recording = recording_handle(Arc::clone(&database));
        (dir, config, database, events, recording)
    });
    AppState {
        config: config.clone(),
        runtime: Runtime::started(Backend::Stub),
        database: Arc::clone(database),
        events: events.clone(),
        recording: recording.clone(),
        streams: StreamRegistry::default(),
        panes: StreamRegistry::default(),
        dictation: Dictation::from_config(config),
        backend: Backends::Stub(slow_stub()),
        drain: Control::new(),
        merges: Merges::new(),
        tools: preflight::Tools::default(),
        retrospect: Retrospective::new(
            config.data_root.clone(),
            config.projects_root.clone(),
            None,
        ),
        update: Update::new(config.data_root.clone(), None),
    }
}

/// How long the harness's stub backend takes per provisioning step.
///
/// Long enough that a test which creates a session and immediately reads its row cannot lose the
/// race against the provisioner that now starts in the background: a session stays
/// `starting` for a minute unless a test asks for a faster stub with [`with_stub`]. Nothing waits
/// that minute — the provisioner is a spawned task and the test's runtime drops it at the end.
pub const SLOW_STUB_STEP: Duration = Duration::from_secs(60);

/// The harness's default stub: one that does not finish while a test is looking.
pub fn slow_stub() -> StubBackend {
    StubBackend::new(SLOW_STUB_STEP)
}

/// A stub that finishes a step in a millisecond, for a test that wants provisioning to *complete*
/// while it waits: the four steps are then four separate commits and the session reaches `idle`.
pub fn fast_stub() -> StubBackend {
    StubBackend::new(Duration::from_millis(1))
}

/// The same state with the stub backend `stub` replaces, so a test can pace or fail provisioning
/// without the backend being decided by a config file inside the handler.
pub fn with_stub(mut state: AppState, stub: StubBackend) -> AppState {
    // The stub's stand-ins record through the state's recording, so a drawing made before a pane attached is a
    // drawing a pane will read back (ADR-0140). The stub's state is shared with the test's own handle, so the
    // recording the test's `stand_in` draws through is this one.
    stub.recording(state.recording.clone());
    state.backend = Backends::Stub(stub);
    state
}

/// A state for a test that writes: its own database in its own directory, so no two tests (and
/// no two `Database::open` calls in one process) share a file.
pub fn state_in(dir: &TempDir, config: Config) -> AppState {
    state_with_writer(dir, config, WriterOptions::default())
}

/// A state whose writer commits on `options.commit_interval`, so a test can hold an event
/// uncommitted and choose which half of a stream's replay window it lands in.
pub fn state_with_writer(dir: &TempDir, mut config: Config, options: WriterOptions) -> AppState {
    // The production defaults are the fixed /var/lib/holosmith layout; a test that passes Config::default() or a
    // partial struct update must not reach the real machine's tree. Explicit roots win.
    let default_root = holosmith_core::config::default_root();
    if config.data_root == default_root.join(holosmith_core::config::DATA_DIR) {
        config.data_root = dir.path().join("data");
    }
    if config.projects_root == default_root.join(holosmith_core::config::PROJECTS_DIR) {
        config.projects_root = dir.path().join("projects");
    }
    let database = Arc::new(Mutex::new(open(dir)));
    let recording = recording_handle(Arc::clone(&database));
    let stub = slow_stub();
    stub.recording(recording.clone());
    let retrospect =
        Retrospective::new(config.data_root.clone(), config.projects_root.clone(), None);
    let update = Update::new(config.data_root.clone(), None);
    let dictation = Dictation::from_config(&config);
    AppState {
        config,
        runtime: Runtime::started(Backend::Stub),
        events: writer_handle_with(Arc::clone(&database), options),
        database,
        recording,
        streams: StreamRegistry::default(),
        panes: StreamRegistry::default(),
        dictation,
        backend: Backends::Stub(stub),
        drain: Control::new(),
        merges: Merges::new(),
        tools: preflight::Tools::default(),
        retrospect,
        update,
    }
}

/// The same state with the Retrospective handle replaced (an HTTP test injecting a scripted broker).
pub fn with_retrospect(mut state: AppState, retrospect: Retrospective) -> AppState {
    state.retrospect = retrospect;
    state
}

/// The same state with the dictation handle replaced (an HTTP test injecting a fake service and limits).
pub fn with_dictation(mut state: AppState, dictation: Dictation) -> AppState {
    state.dictation = dictation;
    state
}

/// The same state with the Update handle replaced (an HTTP test injecting a scripted or fake broker).
pub fn with_update(mut state: AppState, update: Update) -> AppState {
    state.update = update;
    state
}

/// The writer handle for a state's database. The tests that use it emit no events, so the
/// default interval never runs; the thread exits when the state's last handle drops.
fn writer_handle(database: Arc<Mutex<Database>>) -> EventWriter {
    writer_handle_with(database, WriterOptions::default())
}

fn writer_handle_with(database: Arc<Mutex<Database>>, options: WriterOptions) -> EventWriter {
    events::spawn(database, options).0
}

/// The recording handle for a state's database, the one the backends' producers record through and a pane's replay
/// reads pages from.
fn recording_handle(database: Arc<Mutex<Database>>) -> Recording {
    recording::spawn(database, RecordingOptions::default())
}

/// Base64, the way pi encodes an image's `data` field.
///
/// A test-side encoder and not a build-side one: nothing in this build ever *encodes* base64 — the decoder is
/// the half under test — and a body has to be written the way pi writes one. It lives here rather than in each
/// test file so the store's tests and the route's tests cannot disagree about what a valid body looks like.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for group in bytes.chunks(3) {
        let mut held = [0u32; 3];
        for (slot, byte) in group.iter().enumerate() {
            held[slot] = u32::from(*byte);
        }
        let packed = (held[0] << 16) | (held[1] << 8) | held[2];
        for place in 0..4 {
            if place <= group.len() {
                out.push(ALPHABET[((packed >> (18 - 6 * place)) & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The version this build reports, for a payload that names it.
pub fn version() -> String {
    VersionInfo::current().version
}

/// `kill -<signal> <pid>` to a child, through a **shell**, and the exit code that followed.
///
/// The shell is the point: a session sends `kill -TERM …` as a command line and dash answers it itself, so the signal
/// travels the way a container's own does, and the test needs no `kill` file on `PATH` from whichever image it runs in.
/// `std::process::Command::new("kill")` would need exactly that file, which is why the base image carries `procps`: the
/// retired `holosmith smoke` spawned `kill -0` and `kill -TERM` as children (ADR-0109), and the package is still in the
/// list. Nothing in this tree spawns one today — `scripts/smoke.sh`'s liveness check and its stop use the shell's own
/// `kill`, as this helper does.
///
/// A signal that cannot be sent panics with a sentence, and the call **waits** for the child: an ignored status
/// followed by a `wait()` with no deadline is a test that hangs instead of failing, which is how this was found.
pub fn signal(child: &mut std::process::Child, signal: &str) -> i32 {
    let status = std::process::Command::new("sh")
        .args(["-c", &format!("kill -{signal} {}", child.id())])
        .status()
        .expect("a shell is on PATH to send a signal with");
    assert!(
        status.success(),
        "`kill -{signal} {}` failed, so nothing was signalled and the child would never stop",
        child.id()
    );
    child
        .wait()
        .expect("the child is waitable")
        .code()
        .expect("the child exited normally")
}

/// A running app, the handle that stops it, and where it listens.
pub struct Served {
    pub addr: SocketAddr,
    pub counter: RequestCounter,
    stop: Option<oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<Result<(), String>>,
}

impl Served {
    /// Serve `routes` with the guards the default config produces.
    pub async fn start(routes: Routes, grace: Duration) -> Self {
        Self::start_with(routes, Guards::from_config(&Config::default()), grace).await
    }

    /// Serve `routes` behind `guards`, so a test can choose what the machine answers.
    pub async fn start_with(routes: Routes, guards: Guards, grace: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("an ephemeral port is bindable");
        let addr = listener.local_addr().expect("a bound address");
        let (stop, stopped) = oneshot::channel();
        let app = App::new(routes, guards);
        let counter = app.counter();
        let handle = tokio::spawn(async move {
            serve::run(
                listener,
                app,
                ServeOptions {
                    shutdown_grace: grace,
                },
                async move {
                    let _ = stopped.await;
                },
            )
            .await
            .map_err(|error| error.to_string())
        });
        Self {
            addr,
            counter,
            stop: Some(stop),
            handle,
        }
    }

    /// Ask the app to stop; the drain still runs.
    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    /// Stop the app and wait for the serving task to finish.
    pub async fn finish(mut self) -> Result<(), String> {
        self.stop();
        self.join().await
    }

    /// Wait for the serving task, so a test can put its own deadline around the drain.
    pub async fn join(self) -> Result<(), String> {
        self.handle.await.expect("the serving task does not panic")
    }
}

/// An answer as a test reads it: the status, every header, and the body.
///
/// The body is kept **both** ways on purpose: `body` is the text most tests read (an envelope is JSON), and
/// `bytes` is what actually arrived. An image is not text — the lossy conversion turns `\x89` into a
/// replacement character — so a test of a binary answer must compare `bytes`, and comparing `body` there would
/// pass over bytes the server mangled.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub bytes: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// One request/response over a fresh connection, `Connection: close` so the read ends.
pub async fn request(addr: SocketAddr, request: &str) -> Response {
    let mut stream = TcpStream::connect(addr).await.expect("the server accepts");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("the request is written");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("the response is read");
    parse(&raw)
}

/// `get`/`head` for a path, with the host header a browser would send.
pub async fn fetch(addr: SocketAddr, path: &str) -> Response {
    request(
        addr,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
    )
    .await
}

pub async fn fetch_head(addr: SocketAddr, path: &str) -> Response {
    request(
        addr,
        &format!("HEAD {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
    )
    .await
}

pub fn parse(raw: &[u8]) -> Response {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("a response has a header block");
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let payload = raw[split + 4..].to_vec();
    let body = String::from_utf8_lossy(&payload).to_string();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .expect("a status line starts with the code");
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();
    Response {
        status,
        headers,
        body,
        bytes: payload,
    }
}

/// One SSE block: the three fields the client uses.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The SSE `id`, which is the seq.
    pub id: Option<String>,
    /// The SSE `event`, which is the stored kind.
    pub kind: Option<String>,
    pub data: String,
}

impl Frame {
    pub fn parse(block: &str) -> Self {
        let mut frame = Self::default();
        for line in block.lines() {
            // A comment line — axum's keep-alive — has no field name, so it parses to nothing.
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.strip_prefix(' ').unwrap_or(value);
            match name {
                "id" => frame.id = Some(value.to_string()),
                "event" => frame.kind = Some(value.to_string()),
                "data" => {
                    if !frame.data.is_empty() {
                        frame.data.push('\n');
                    }
                    frame.data.push_str(value);
                }
                _ => {}
            }
        }
        frame
    }

    pub fn seq(&self) -> i64 {
        self.id
            .as_deref()
            .expect("the frame carries an id")
            .parse()
            .expect("the id is the seq")
    }
}

/// An open stream: the answer's head, then one block at a time.
pub struct Sse {
    socket: TcpStream,
    pending: Vec<u8>,
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl Sse {
    /// Open a stream for `session`, resuming after `last_event_id` when one is given.
    pub async fn connect(addr: SocketAddr, session: &str, last_event_id: Option<i64>) -> Self {
        let mut socket = TcpStream::connect(addr).await.expect("the server accepts");
        let mut request = format!(
            "GET /api/sessions/{session}/events HTTP/1.0\r\nHost: 127.0.0.1\r\n\
             Connection: close\r\n"
        );
        if let Some(seq) = last_event_id {
            request.push_str(&format!("Last-Event-ID: {seq}\r\n"));
        }
        request.push_str("\r\n");
        socket
            .write_all(request.as_bytes())
            .await
            .expect("the request is written");

        let mut head = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            if let Some(end) = head.windows(4).position(|window| window == b"\r\n\r\n") {
                let body = head.split_off(end + 4);
                let answer = parse(&head);
                return Self {
                    socket,
                    pending: body,
                    status: answer.status,
                    headers: answer.headers,
                };
            }
            let read = tokio::time::timeout(PATIENCE, socket.read(&mut chunk))
                .await
                .expect("the answer starts within the deadline")
                .expect("the answer is readable");
            assert!(read > 0, "the server closed before answering");
            head.extend_from_slice(&chunk[..read]);
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The next block, or `None` once the server ends the stream.
    pub async fn next_block(&mut self, bound: Duration) -> Option<Frame> {
        let deadline = Instant::now() + bound;
        loop {
            if let Some(end) = self.pending.windows(2).position(|window| window == b"\n\n") {
                let block: Vec<u8> = self.pending.drain(..end + 2).collect();
                let text = String::from_utf8(block[..block.len() - 2].to_vec())
                    .expect("an SSE block is UTF-8");
                return Some(Frame::parse(&text));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "no SSE block arrived within {bound:?}; pending: {:?}",
                String::from_utf8_lossy(&self.pending)
            );
            let mut chunk = [0u8; 4096];
            match tokio::time::timeout(remaining, self.socket.read(&mut chunk)).await {
                Err(_) => panic!("no SSE block arrived within {bound:?}"),
                Ok(Ok(0)) => {
                    assert!(
                        self.pending.is_empty(),
                        "the stream ended mid-block: {:?}",
                        String::from_utf8_lossy(&self.pending)
                    );
                    return None;
                }
                Ok(Ok(read)) => self.pending.extend_from_slice(&chunk[..read]),
                Ok(Err(error)) => panic!("the stream could not be read: {error}"),
            }
        }
    }

    /// The next `count` blocks, failing if the stream ends first.
    pub async fn take(&mut self, count: usize, bound: Duration) -> Vec<Frame> {
        let mut frames = Vec::with_capacity(count);
        for _ in 0..count {
            frames.push(
                self.next_block(bound)
                    .await
                    .expect("the stream ended before the events ran out"),
            );
        }
        frames
    }

    /// Every remaining block, which means reading until the stream ends.
    pub async fn drain(&mut self, bound: Duration) -> Vec<Frame> {
        let mut frames = Vec::new();
        while let Some(frame) = self.next_block(bound).await {
            frames.push(frame);
        }
        frames
    }

    /// Whether the server wrote nothing at all within `bound`.
    pub async fn quiet_for(&mut self, bound: Duration) -> bool {
        assert!(
            self.pending.is_empty(),
            "a block was already waiting: {:?}",
            String::from_utf8_lossy(&self.pending)
        );
        let mut chunk = [0u8; 64];
        match tokio::time::timeout(bound, self.socket.read(&mut chunk)).await {
            Err(_) => true,
            Ok(Ok(read)) => {
                self.pending.extend_from_slice(&chunk[..read]);
                false
            }
            Ok(Err(_)) => false,
        }
    }
}

/// How long a test waits for something the server does before calling it stuck. One value for
/// every socket-level test, so no two of them disagree about what "slow" means.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// A WebSocket client the tests drive a pane with: the handshake and the frame codec, by hand.
///
/// Chosen over a `tokio-tungstenite` dev-dependency on purpose (ADR-0138): one route needs a client, the crate would
/// be a second implementation of a protocol the server is being measured on, and the framing is what a browser
/// writes — masked client frames, unmasked server frames. The key is RFC 6455's own example, which is a constant
/// because a test has nothing to hide.
const PANE_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// One frame a pane received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneFrame {
    Binary(Vec<u8>),
    Text(String),
    Close { code: Option<u16>, reason: String },
    Ping(Vec<u8>),
    Pong(Vec<u8>),
}

/// An open pane: the handshake's answer, then frames.
#[derive(Debug)]
pub struct Pane {
    socket: TcpStream,
    pending: Vec<u8>,
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl Pane {
    /// Open a pane on `session`, carrying `origin` when one is given.
    ///
    /// `Err` is the answer when the handshake refused: the envelope, as any other request would read it, so a test
    /// can assert the code rather than a socket's disconnection.
    pub async fn connect(
        addr: SocketAddr,
        session: &str,
        origin: Option<&str>,
    ) -> Result<Self, Response> {
        Self::open(addr, session, origin, None).await
    }

    /// Open a pane with a query the caller spells: `since=<seq>` is the resume point a pane that has drawn some of
    /// the record asks for, and any other spelling is a refusal a test reads as the envelope.
    pub async fn connect_query(
        addr: SocketAddr,
        session: &str,
        origin: Option<&str>,
        query: &str,
    ) -> Result<Self, Response> {
        Self::open(addr, session, origin, Some(query)).await
    }

    async fn open(
        addr: SocketAddr,
        session: &str,
        origin: Option<&str>,
        query: Option<&str>,
    ) -> Result<Self, Response> {
        let mut socket = TcpStream::connect(addr).await.expect("the server accepts");
        let path = match query {
            Some(query) => format!("/api/sessions/{session}/terminal?{query}"),
            None => format!("/api/sessions/{session}/terminal"),
        };
        let mut request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {PANE_KEY}\r\n\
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
            return Ok(Self {
                socket,
                pending,
                status: answer.status,
                headers: answer.headers,
            });
        }
        // A refusal is an ordinary response with a length, so the socket stays open: the body is read to its length
        // rather than to the end of the connection.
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

    /// Write `bytes` as one binary message, which is what a keystroke is.
    pub async fn write(&mut self, bytes: &[u8]) {
        self.send(0x2, bytes).await;
    }

    /// Write `text` as one text message, which is what carries a pane's grid and nothing else.
    pub async fn text(&mut self, text: &str) {
        self.send(0x1, text.as_bytes()).await;
    }

    /// Send one masked client frame: the opcode, the length, a mask and the masked payload.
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

    /// The next frame that is not the seq frame naming the bytes before it.
    ///
    /// A text frame down is `{"seq": n}` and nothing else, one after each page and one after each live chunk
    /// (ADR-0180). A test whose subject is the bytes, or the close, reads through them here; one whose subject is
    /// the mark reads [`PaneFrame::Text`] itself.
    pub async fn next_drawn(&mut self, bound: Duration) -> Option<PaneFrame> {
        loop {
            match self.next(bound).await? {
                PaneFrame::Text(text) => assert!(
                    text.starts_with("{\"seq\":") && text.ends_with('}'),
                    "a text frame down is one seq frame: {text}"
                ),
                frame => return Some(frame),
            }
        }
    }

    /// The next frame, or `None` once the server ends the connection.
    pub async fn next(&mut self, bound: Duration) -> Option<PaneFrame> {
        let deadline = Instant::now() + bound;
        loop {
            if let Some(frame) = self.take() {
                return Some(frame);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "no frame arrived within {bound:?}; pending: {:?}",
                self.pending
            );
            let mut chunk = [0u8; 4096];
            match tokio::time::timeout(remaining, self.socket.read(&mut chunk)).await {
                Err(_) => panic!(
                    "no frame arrived within {bound:?}; pending: {:?}",
                    self.pending
                ),
                Ok(Ok(0)) => {
                    assert!(
                        self.pending.is_empty(),
                        "the connection ended mid-frame: {:?}",
                        self.pending
                    );
                    return None;
                }
                Ok(Ok(read)) => self.pending.extend_from_slice(&chunk[..read]),
                Ok(Err(error)) => panic!("the pane could not be read: {error}"),
            }
        }
    }

    /// Whether the server ended this connection within `bound`.
    ///
    /// A close frame, an end of file and a reset all count, because what a client sees when the server ends a
    /// connection it was still being sent bytes on depends on what the kernel had buffered: a message over the
    /// bound is answered with a `1009` close, and a reset of the same connection is the same fact arriving a
    /// different way. A test that means "the pane ended" reads this rather than one frame shape.
    pub async fn ended(&mut self, bound: Duration) -> bool {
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

    /// One frame out of what has arrived, or `None` when the rest is still in the socket.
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
            opcode => panic!("the server sent opcode {opcode:#x}"),
        })
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A git repository at `dir` with one empty commit, and nothing else: no remote, no configuration, no
/// hooks.
///
/// The identity is passed on the commit's own command line rather than written into the repository's
/// config, because a test must not depend on the machine's `user.email` having been set — and because a
/// repository whose config this harness wrote would be a second thing to keep clean.
pub fn repository(dir: &Path) {
    std::fs::create_dir_all(dir).expect("the repository directory is creatable");
    git(dir, &["init", "--quiet"]);
    git(
        dir,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "the first commit",
        ],
    );
}

/// A repository in `dir` whose default branch is `branch`, with one commit.
///
/// `-b` rather than [`repository`] where the branch *is* the question: `[merge] targets` names `main` and
/// `master`, so a test about a merge has to say which one this repository has rather than inherit
/// whatever `init.defaultBranch` the machine was installed with.
pub fn repository_on(dir: &Path, branch: &str) {
    std::fs::create_dir_all(dir).expect("the repository directory is creatable");
    git(dir, &["init", "--quiet", "-b", branch]);
    git(
        dir,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "the first commit",
        ],
    );
}

/// Run `git` in `dir` and answer its trimmed stdout; a non-zero exit panics with git's own words.
///
/// `-c user.*` on every call, so a commit needs no repository configuration (see [`repository`]).
pub fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=holosmith-test",
            "-c",
            "user.email=test@example",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?} in {} failed: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// The commit `HEAD` names in `dir`.
pub fn head(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])
}

/// Whether `dir` still holds a branch called `branch`.
pub fn branch_exists(dir: &Path, branch: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--verify", "--quiet", branch])
        .output()
        .expect("git runs")
        .status
        .success()
}

/// Every worktree git has registered in `dir`, as paths — the repository's own first, then one per
/// session.
pub fn worktrees(dir: &Path) -> Vec<String> {
    holosmith_controller::git::worktree::registrations(dir)
        .expect("git runs")
        .into_iter()
        .map(|path| path.display().to_string())
        .collect()
}

// ---- scripted Retrospective broker -------------------------------------------------

/// The staging observation a scripted broker takes when it receives `RunRetrospect`.
#[derive(Debug, Clone, Default)]
pub struct StagingView {
    pub staging_exists: bool,
    pub prompt: Option<String>,
    pub models: Option<String>,
    pub settings: Option<String>,
    pub report_copies: Vec<String>,
}

/// What the scripted broker does for one `RunRetrospect`.
#[derive(Debug, Clone)]
pub struct ScriptPlan {
    pub exit_code: i32,
    pub diagnostics: String,
    pub report: Option<String>,
    pub coverage: Option<String>,
}

impl Default for ScriptPlan {
    fn default() -> Self {
        Self {
            exit_code: 0,
            diagnostics: String::new(),
            report: Some("# Retrospective\n".to_string()),
            coverage: None,
        }
    }
}

/// A `BrokerPort` test adapter that records every request and scripts the Retrospective run's staging files.
#[derive(Debug)]
pub struct ScriptBroker {
    data_root: PathBuf,
    plan: Mutex<ScriptPlan>,
    operations: Mutex<Vec<holosmith_core::broker_protocol::Operation>>,
    view: Mutex<Option<StagingView>>,
    gate: Mutex<Option<std::sync::Arc<tokio::sync::Notify>>>,
    run_calls: std::sync::atomic::AtomicUsize,
}

impl ScriptBroker {
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        Self {
            data_root: data_root.into(),
            plan: Mutex::new(ScriptPlan::default()),
            operations: Mutex::new(Vec::new()),
            view: Mutex::new(None),
            gate: Mutex::new(None),
            run_calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub fn set_plan(&self, plan: ScriptPlan) {
        *self.plan.lock().expect("plan lock") = plan;
    }

    pub fn view(&self) -> Option<StagingView> {
        self.view.lock().expect("view lock").clone()
    }

    pub fn operations(&self) -> Vec<holosmith_core::broker_protocol::Operation> {
        self.operations.lock().expect("ops lock").clone()
    }

    pub fn run_calls(&self) -> usize {
        self.run_calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Hold the next Retrospective run until the returned notification is triggered once.
    pub fn pause_run(&self) -> std::sync::Arc<tokio::sync::Notify> {
        let notify = std::sync::Arc::new(tokio::sync::Notify::new());
        *self.gate.lock().expect("gate lock") = Some(std::sync::Arc::clone(&notify));
        notify
    }

    fn capture(&self) -> StagingView {
        let data_root = &self.data_root;
        let staging = holosmith_core::retrospect::staging(data_root);
        let out = holosmith_core::retrospect::out_dir(data_root);
        let reports = holosmith_core::retrospect::reports_snapshot(data_root);
        let read = |path: &std::path::Path| std::fs::read_to_string(path).ok();
        let mut report_copies: Vec<String> = std::fs::read_dir(&reports)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        report_copies.sort();
        StagingView {
            staging_exists: staging.exists(),
            prompt: read(&out.join(holosmith_core::retrospect::PROMPT_FILE)),
            models: read(&holosmith_core::retrospect::pi_home(data_root).join("models.json")),
            settings: read(&holosmith_core::retrospect::pi_home(data_root).join("settings.json")),
            report_copies,
        }
    }
}

impl holosmith_controller::broker_client::BrokerPort for ScriptBroker {
    fn request<'a>(
        &'a self,
        operation: holosmith_core::broker_protocol::Operation,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        holosmith_core::broker_protocol::Outcome,
                        holosmith_controller::broker_client::BrokerError,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            self.operations
                .lock()
                .expect("ops lock")
                .push(operation.clone());
            match operation {
                holosmith_core::broker_protocol::Operation::RunRetrospect => {
                    self.run_calls
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    *self.view.lock().expect("view lock") = Some(self.capture());
                    let gate = self.gate.lock().expect("gate lock").clone();
                    if let Some(gate) = gate {
                        gate.notified().await;
                        *self.gate.lock().expect("gate lock") = None;
                    }
                    let plan = self.plan.lock().expect("plan lock").clone();
                    let out = holosmith_core::retrospect::out_dir(&self.data_root);
                    if plan.exit_code == 0 {
                        let _ = std::fs::create_dir_all(&out);
                        if let Some(report) = plan.report {
                            let _ = std::fs::write(
                                out.join(holosmith_core::retrospect::REPORT_FILE),
                                report,
                            );
                        }
                        if let Some(coverage) = plan.coverage {
                            let _ = std::fs::write(
                                out.join(holosmith_core::retrospect::COVERAGE_FILE),
                                coverage,
                            );
                        }
                    }
                    Ok(holosmith_core::broker_protocol::Outcome::Retrospect {
                        exit_code: plan.exit_code,
                        diagnostics: plan.diagnostics,
                    })
                }
                holosmith_core::broker_protocol::Operation::CleanupRetrospect => {
                    Ok(holosmith_core::broker_protocol::Outcome::Ok)
                }
                other => Err(holosmith_controller::broker_client::BrokerError::new(
                    "unsupported",
                    format!("the scripted broker does not answer {other:?}"),
                )),
            }
        })
    }

    fn attach<'a>(
        &'a self,
        session_id: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        holosmith_controller::broker_client::StreamConnection,
                        holosmith_controller::broker_client::BrokerError,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            Err(holosmith_controller::broker_client::BrokerError::new(
                "unsupported",
                format!("the scripted broker has no terminal for {session_id}"),
            ))
        })
    }
}

/// A state for Retrospective API tests: the given roots' database and the supplied handle.
pub fn retrospective_state(dir: &TempDir, config: Config, retrospect: Retrospective) -> AppState {
    with_retrospect(state_in(dir, config), retrospect)
}

/// A state for Update API tests: the given roots' database and the supplied update handle.
pub fn update_state(dir: &TempDir, config: Config, update: Update) -> AppState {
    with_update(state_in(dir, config), update)
}
