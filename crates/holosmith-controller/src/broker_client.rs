//! The controller's client for the broker's semantic Unix-socket interface.
//!
//! One port with two adapters: [`UnixBroker`] owns the socket, framing, timeouts and refusal mapping, and
//! [`FakeBroker`] is the in-process adapter controller tests drive without a daemon. Every call opens a fresh
//! connection, so a restarted broker is picked up by the next request; an attached session keeps one connection
//! for its stream lifetime.

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use holosmith_core::broker_protocol::{
    MAX_FRAME_BYTES, Operation, Outcome, Reply, Request, SelfTestOutcome, StreamMessage,
    UPDATER_CONTAINER_NAME,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::UnixStream;

/// How long a non-build semantic request may take.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a request that may build an image may take; the broker's own build bounds are shorter.
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(3600);

/// How long establishing a broker connection may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long writing one attached stream frame may take.
pub const STREAM_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// A refusal or transport failure from the broker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerError {
    code: String,
    sentence: String,
    fetch: Option<String>,
}

impl BrokerError {
    pub fn new(code: impl Into<String>, sentence: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            sentence: sentence.into(),
            fetch: None,
        }
    }

    pub fn new_with_fetch(
        code: impl Into<String>,
        sentence: impl Into<String>,
        fetch: Option<String>,
    ) -> Self {
        Self {
            code: code.into(),
            sentence: sentence.into(),
            fetch,
        }
    }

    /// The pinned-fetch class the broker carried, when an image build classified one.
    pub fn fetch(&self) -> Option<&str> {
        self.fetch.as_deref()
    }

    /// The stable refusal code, or a transport error's own code.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// The operator-readable sentence.
    pub fn sentence(&self) -> &str {
        &self.sentence
    }
}

impl fmt::Display for BrokerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.sentence)
    }
}

impl std::error::Error for BrokerError {}

/// The broker socket this machine's controller uses by default.
pub fn default_socket(data_root: &Path) -> PathBuf {
    holosmith_core::config::admin_dir(data_root).join("broker.sock")
}

fn operation_timeout(operation: &Operation) -> Duration {
    match operation {
        Operation::CreateSession { .. }
        | Operation::SessionImage { .. }
        | Operation::BuildProjectImage { .. }
        | Operation::BuildCompanionImage { .. }
        | Operation::CreateCompanion { .. } => BUILD_TIMEOUT,
        // The broker bounds the run itself; the client waits long enough for its cleanup and reply.
        Operation::RunRetrospect => {
            Duration::from_secs(holosmith_core::retrospect::RUN_TIMEOUT_SECS.saturating_add(60))
        }
        // The broker's detached launch is bounded by its own 90 s start timeout.
        Operation::LaunchUpdater => Duration::from_secs(120),
        _ => DEFAULT_TIMEOUT,
    }
}

fn io_error(socket: &Path, error: &std::io::Error) -> BrokerError {
    BrokerError::new(
        "broker_unavailable",
        format!(
            "the broker at {} could not be reached ({error}): start the broker on this machine, or set the \
             machine's data root so the controller finds its socket",
            socket.display()
        ),
    )
}

fn timeout_error(operation: &str) -> BrokerError {
    BrokerError::new(
        "broker_timeout",
        format!("the broker did not answer {operation} in time"),
    )
}

/// One attached session stream, in either adapter.
pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

/// The stream end of an attached session.
pub struct StreamConnection {
    inner: Box<dyn AsyncStream>,
}

impl StreamConnection {
    pub fn new<S: AsyncStream + 'static>(stream: S) -> Self {
        Self {
            inner: Box::new(stream),
        }
    }

    /// Split into a frame reader and a frame writer so reading and writing are independent tasks.
    pub fn into_split(self) -> (StreamReader, StreamWriter) {
        let (read, write) = tokio::io::split(self.inner);
        (StreamReader { inner: read }, StreamWriter { inner: write })
    }
}

impl fmt::Debug for StreamConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StreamConnection")
    }
}

/// The reading half of an attached stream.
pub struct StreamReader {
    inner: ReadHalf<Box<dyn AsyncStream>>,
}

impl StreamReader {
    /// Read one stream message, or `None` at a clean end of stream.
    pub async fn read(&mut self) -> Result<Option<StreamMessage>, BrokerError> {
        read_async_frame(&mut self.inner)
            .await
            .map_err(|error| BrokerError::new("broker_protocol", error.sentence))
    }
}

/// The writing half of an attached stream.
pub struct StreamWriter {
    inner: WriteHalf<Box<dyn AsyncStream>>,
}

impl StreamWriter {
    /// Write one input frame with the client's bound.
    pub async fn write(&mut self, message: &StreamMessage) -> Result<(), BrokerError> {
        match tokio::time::timeout(
            STREAM_WRITE_TIMEOUT,
            write_async_frame(&mut self.inner, message),
        )
        .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(BrokerError::new("broker_protocol", error.sentence)),
            Err(_) => Err(BrokerError::new(
                "broker_timeout",
                "writing to the broker's attached session stream took too long",
            )),
        }
    }
}

/// The broker client port: one request/reply call and one attached stream.
pub trait BrokerPort: Send + Sync + fmt::Debug {
    fn request<'a>(
        &'a self,
        operation: Operation,
    ) -> Pin<Box<dyn Future<Output = Result<Outcome, BrokerError>> + Send + 'a>>;

    fn attach<'a>(
        &'a self,
        session_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<StreamConnection, BrokerError>> + Send + 'a>>;
}

/// The broker client port's other name, for callers that hold `Arc<dyn BrokerClient>`.
pub use BrokerPort as BrokerClient;

/// The in-process fake adapter's other name.
pub use FakeBroker as FakeBrokerClient;

/// The Unix-socket adapter: framing, timeouts, fresh connection per call and refusal mapping.
#[derive(Debug, Clone)]
pub struct UnixBroker {
    socket: PathBuf,
    timeout: Option<Duration>,
    next_id: Arc<AtomicU64>,
}

impl UnixBroker {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            timeout: None,
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// The same adapter with a shorter, fixed request timeout (tests use this for a silent broker).
    pub fn with_timeout(socket: impl Into<PathBuf>, timeout: Duration) -> Self {
        Self {
            socket: socket.into(),
            timeout: Some(timeout),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// One request from synchronous startup code, using the same framing and refusal mapping.
    pub fn request_blocking(&self, operation: Operation) -> Result<Outcome, BrokerError> {
        use holosmith_core::broker_protocol::{FrameError, read_frame, write_frame};
        use std::os::unix::net::UnixStream as StdUnixStream;
        let connect_timeout = self.timeout.unwrap_or(CONNECT_TIMEOUT);
        let socket = self.socket.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(StdUnixStream::connect(&socket));
        });
        let mut stream = match receiver.recv_timeout(connect_timeout) {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => return Err(io_error(&self.socket, &error)),
            Err(_) => {
                return Err(BrokerError::new(
                    "broker_timeout",
                    format!(
                        "the broker socket {} did not accept a connection in time",
                        self.socket.display()
                    ),
                ));
            }
        };
        let timeout = self
            .timeout
            .unwrap_or_else(|| operation_timeout(&operation));
        let label = operation_label(&operation);
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = Request { id, operation };
        let timed_out = |error: &FrameError| {
            matches!(
                error,
                FrameError::Io(io)
                    if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
            )
        };
        if let Err(error) = write_frame(&mut stream, &request) {
            if timed_out(&error) {
                return Err(timeout_error(label));
            }
            return Err(BrokerError::new(
                "broker_protocol",
                format!("the broker request could not be written ({error})"),
            ));
        }
        let reply: Option<Reply> = match read_frame(&mut stream) {
            Ok(reply) => reply,
            Err(error) => {
                if timed_out(&error) {
                    return Err(timeout_error(label));
                }
                return Err(BrokerError::new(
                    "broker_protocol",
                    format!("the broker reply could not be read ({error})"),
                ));
            }
        };
        let reply = reply.ok_or_else(|| {
            BrokerError::new(
                "broker_protocol",
                "the broker closed the connection before answering",
            )
        })?;
        if reply.id != id {
            return Err(BrokerError::new(
                "broker_protocol",
                format!(
                    "the broker answered request {id} with a reply for {}",
                    reply.id
                ),
            ));
        }
        map_outcome(reply.outcome)
    }

    async fn connect(&self) -> Result<UnixStream, BrokerError> {
        match tokio::time::timeout(CONNECT_TIMEOUT, UnixStream::connect(&self.socket)).await {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(error)) => Err(io_error(&self.socket, &error)),
            Err(_) => Err(BrokerError::new(
                "broker_unavailable",
                format!(
                    "the broker socket {} did not accept a connection in time",
                    self.socket.display()
                ),
            )),
        }
    }

    async fn request_once(&self, operation: Operation) -> Result<Outcome, BrokerError> {
        let mut stream = self.connect().await?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = Request { id, operation };
        let timeout = self
            .timeout
            .unwrap_or_else(|| operation_timeout(&request.operation));
        let label = operation_label(&request.operation);
        let answered = tokio::time::timeout(timeout, async {
            write_async_frame(&mut stream, &request)
                .await
                .map_err(|error| BrokerError::new("broker_protocol", error.sentence))?;
            let reply: Option<Reply> = read_async_frame(&mut stream)
                .await
                .map_err(|error| BrokerError::new("broker_protocol", error.sentence))?;
            let reply = reply.ok_or_else(|| {
                BrokerError::new(
                    "broker_protocol",
                    "the broker closed the connection before answering",
                )
            })?;
            if reply.id != id {
                return Err(BrokerError::new(
                    "broker_protocol",
                    format!(
                        "the broker answered request {id} with a reply for {}",
                        reply.id
                    ),
                ));
            }
            Ok(reply.outcome)
        })
        .await;
        match answered {
            Ok(Ok(outcome)) => map_outcome(outcome),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(timeout_error(label)),
        }
    }
}

fn map_outcome(outcome: Outcome) -> Result<Outcome, BrokerError> {
    match outcome {
        Outcome::Refused {
            code,
            sentence,
            fetch,
        } => Err(BrokerError::new_with_fetch(code, sentence, fetch)),
        other => Ok(other),
    }
}

fn operation_label(operation: &Operation) -> &'static str {
    match operation {
        Operation::Ping => "ping",
        Operation::List { .. } => "list",
        Operation::Sweep { .. } => "sweep",
        Operation::EnsureNetwork { .. } => "ensure network",
        Operation::RemoveNetwork { .. } => "remove network",
        Operation::CreateSession { .. } => "create session",
        Operation::StartSession { .. } => "start session",
        Operation::SessionImage { .. } => "session image",
        Operation::ImageProgress { .. } => "image progress",
        Operation::AttachSession { .. } => "attach session",
        Operation::StopSession { .. } => "stop session",
        Operation::RemoveSession { .. } => "remove session",
        Operation::RemoveSessionStorage { .. } => "remove session storage",
        Operation::MeasureSessionStorage { .. } => "measure session storage",
        Operation::AdoptWorktree { .. } => "adopt worktree",
        Operation::AttachProxy { .. } => "attach proxy",
        Operation::DetachProxy { .. } => "detach proxy",
        Operation::BuildProjectImage { .. } => "build project image",
        Operation::BuildCompanionImage { .. } => "build companion image",
        Operation::CreateCompanion { .. } => "create companion",
        Operation::StopCompanions { .. } => "stop companions",
        Operation::RemoveCompanions { .. } => "remove companions",
        Operation::Inspect { .. } => "inspect",
        Operation::Exists { .. } => "exists",
        Operation::SelfTest => "self test",
        Operation::RunRetrospect => "run retrospect",
        Operation::CleanupRetrospect => "cleanup retrospect",
        Operation::LaunchUpdater => "launch updater",
    }
}

impl BrokerPort for UnixBroker {
    fn request<'a>(
        &'a self,
        operation: Operation,
    ) -> Pin<Box<dyn Future<Output = Result<Outcome, BrokerError>> + Send + 'a>> {
        Box::pin(self.request_once(operation))
    }

    fn attach<'a>(
        &'a self,
        session_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<StreamConnection, BrokerError>> + Send + 'a>> {
        Box::pin(async move {
            let mut stream = self.connect().await?;
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let request = Request {
                id,
                operation: Operation::AttachSession {
                    session_id: session_id.to_string(),
                },
            };
            let timeout = self.timeout.unwrap_or(DEFAULT_TIMEOUT);
            let reply = match tokio::time::timeout(timeout, async {
                write_async_frame(&mut stream, &request)
                    .await
                    .map_err(|error| BrokerError::new("broker_protocol", error.sentence))?;
                let reply: Option<Reply> = read_async_frame(&mut stream)
                    .await
                    .map_err(|error| BrokerError::new("broker_protocol", error.sentence))?;
                reply.ok_or_else(|| {
                    BrokerError::new(
                        "broker_protocol",
                        "the broker closed the connection before answering attach",
                    )
                })
            })
            .await
            {
                Ok(Ok(reply)) => reply,
                Ok(Err(error)) => return Err(error),
                Err(_) => return Err(timeout_error("attach session")),
            };
            if reply.id != id {
                return Err(BrokerError::new(
                    "broker_protocol",
                    format!(
                        "the broker answered attach request {id} with a reply for {}",
                        reply.id
                    ),
                ));
            }
            match reply.outcome {
                Outcome::Attached { .. } => Ok(StreamConnection::new(stream)),
                Outcome::Refused {
                    code,
                    sentence,
                    fetch,
                } => Err(BrokerError::new_with_fetch(code, sentence, fetch)),
                other => Err(BrokerError::new(
                    "broker_protocol",
                    format!(
                        "the broker answered attach with {other:?} instead of an attached session"
                    ),
                )),
            }
        })
    }
}

#[derive(Debug, Clone)]
struct AttachPlan {
    initial_output: Vec<u8>,
    initial_error: Vec<u8>,
    echo: bool,
    exit_immediately: Option<i32>,
    exit_on_input: Option<i32>,
}

impl Default for AttachPlan {
    fn default() -> Self {
        Self {
            initial_output: b"ready".to_vec(),
            initial_error: Vec::new(),
            echo: true,
            exit_immediately: None,
            exit_on_input: None,
        }
    }
}

#[derive(Debug, Default)]
struct FakeState {
    operations: Vec<Operation>,
    responses: Vec<(Operation, Outcome)>,
    next_outcome: Option<Outcome>,
    next_unattached_devices: Option<Vec<String>>,
    next_failure: Option<BrokerError>,
    attach_failure: Option<BrokerError>,
    attach_plan: AttachPlan,
    attach_calls: Vec<String>,
    inputs: Vec<Vec<u8>>,
    attach_count: usize,
    image_progress: Option<String>,
    image_gate: Option<Arc<tokio::sync::Notify>>,
}

/// The in-process fake broker adapter for controller tests.
#[derive(Debug, Clone)]
pub struct FakeBroker {
    state: Arc<Mutex<FakeState>>,
}

/// The in-process adapter's other name, matching the issue's vocabulary.
pub type InProcessBroker = FakeBroker;

impl Default for FakeBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBroker {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeState::default())),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queue an exact response for one operation.
    pub fn respond(&self, operation: Operation, outcome: Outcome) -> &Self {
        self.lock().responses.push((operation, outcome));
        self
    }

    /// Queue the next response regardless of operation.
    pub fn queue(&self, outcome: Outcome) -> &Self {
        self.lock().next_outcome = Some(outcome);
        self
    }

    /// Make the next session create report these logical devices as unattached, in order.
    pub fn unattached_devices_on_next_create(&self, devices: &[&str]) -> &Self {
        self.lock().next_unattached_devices =
            Some(devices.iter().map(|device| (*device).to_string()).collect());
        self
    }

    /// Make the next request fail with a transport-style error.
    pub fn fail_next(&self, code: &str, sentence: &str) -> &Self {
        self.lock().next_failure = Some(BrokerError::new(code, sentence));
        self
    }

    /// Hold the next session-image request until the returned notification is triggered, so a test can observe
    /// the progress polls a slow build allows.
    pub fn pause_session_image(&self) -> Arc<tokio::sync::Notify> {
        let notify = Arc::new(tokio::sync::Notify::new());
        self.lock().image_gate = Some(Arc::clone(&notify));
        notify
    }

    /// Set the phrase `Operation::ImageProgress` reports.
    pub fn set_image_progress(&self, phrase: Option<&str>) {
        self.lock().image_progress = phrase.map(str::to_string);
    }

    /// Make the next attach call fail with this refusal.
    pub fn fail_attach(&self, code: &str, sentence: &str) -> &Self {
        self.lock().attach_failure = Some(BrokerError::new(code, sentence));
        self
    }

    /// Configure the next attached session's scripted output and exit.
    pub fn attach_output(&self, bytes: &[u8]) -> &Self {
        self.lock().attach_plan.initial_output = bytes.to_vec();
        self
    }

    pub fn attach_error(&self, bytes: &[u8]) -> &Self {
        self.lock().attach_plan.initial_error = bytes.to_vec();
        self
    }

    pub fn attach_echo(&self, echo: bool) -> &Self {
        self.lock().attach_plan.echo = echo;
        self
    }

    pub fn attach_exit(&self, code: i32) -> &Self {
        self.lock().attach_plan.exit_immediately = Some(code);
        self
    }

    pub fn attach_exit_on_input(&self, code: i32) -> &Self {
        self.lock().attach_plan.exit_on_input = Some(code);
        self
    }

    /// Every request operation this fake received, in order.
    pub fn operations(&self) -> Vec<Operation> {
        self.lock().operations.clone()
    }

    /// Forget the recorded request operations and attach calls, so a test can read one lifecycle phase alone.
    pub fn clear_operations(&self) {
        let mut state = self.lock();
        state.operations.clear();
        state.attach_calls.clear();
        state.inputs.clear();
    }

    /// Every attach request this fake received, in order.
    pub fn attach_calls(&self) -> Vec<String> {
        self.lock().attach_calls.clone()
    }

    /// Every input byte frame a fake attached session received.
    pub fn inputs(&self) -> Vec<Vec<u8>> {
        self.lock().inputs.clone()
    }

    fn default_outcome(&self, operation: &Operation) -> Outcome {
        match operation {
            Operation::Ping => Outcome::Pong,
            Operation::List { .. } => Outcome::Names { names: Vec::new() },
            Operation::Sweep { .. } => Outcome::Removed { count: 0 },
            Operation::EnsureNetwork { .. }
            | Operation::RemoveNetwork { .. }
            | Operation::RemoveSession { .. }
            | Operation::RemoveSessionStorage { .. }
            | Operation::AdoptWorktree { .. }
            | Operation::StopCompanions { .. }
            | Operation::RemoveCompanions { .. } => Outcome::Ok,
            Operation::CreateSession { session } => Outcome::Created {
                name: format!("s_{}", session.session_id),
                unattached_devices: Vec::new(),
            },
            Operation::StartSession { session_id } => Outcome::Started {
                name: format!("s_{session_id}"),
            },
            Operation::AttachSession { session_id } => Outcome::Attached {
                name: format!("s_{session_id}"),
            },
            Operation::StopSession { .. } => Outcome::Stopped { stopped: true },
            Operation::AttachProxy { .. } => Outcome::Joined { joined: true },
            Operation::DetachProxy { .. } => Outcome::Joined { joined: false },
            Operation::BuildProjectImage { .. } | Operation::BuildCompanionImage { .. } => {
                Outcome::Built {
                    sentence: "built".to_string(),
                    images: Vec::new(),
                }
            }
            Operation::CreateCompanion { companion, .. } => Outcome::Created {
                name: companion.name.clone(),
                unattached_devices: Vec::new(),
            },
            Operation::Inspect { subject, .. } => match subject {
                holosmith_core::broker_protocol::InspectSubject::Container => {
                    Outcome::ContainerState {
                        exists: true,
                        running: true,
                    }
                }
                holosmith_core::broker_protocol::InspectSubject::ImageLabels => Outcome::Labels {
                    labels: Default::default(),
                },
                holosmith_core::broker_protocol::InspectSubject::NetworkGateway => {
                    Outcome::Gateway { address: None }
                }
            },
            Operation::Exists { subject, .. } => match subject {
                holosmith_core::broker_protocol::ExistsSubject::ContainerRunning => {
                    Outcome::Exists { exists: true }
                }
                _ => Outcome::Exists { exists: false },
            },
            Operation::MeasureSessionStorage { .. } => Outcome::StorageSize { kib: 0 },
            Operation::SessionImage { .. } => Outcome::SessionImage {
                image: "holosmith-base:test".to_string(),
                pi_version: holosmith_core::pins::pi_version().to_string(),
                subagents: true,
            },
            Operation::ImageProgress { .. } => Outcome::ImageProgress { note: None },
            Operation::SelfTest => Outcome::SelfTest {
                result: SelfTestOutcome::Passed,
                diagnostics: Vec::new(),
            },
            Operation::RunRetrospect => Outcome::Retrospect {
                exit_code: 0,
                diagnostics: String::new(),
            },
            Operation::CleanupRetrospect => Outcome::Ok,
            Operation::LaunchUpdater => Outcome::Started {
                name: UPDATER_CONTAINER_NAME.to_string(),
            },
        }
    }

    fn answer(&self, operation: &Operation) -> Result<Outcome, BrokerError> {
        let mut state = self.lock();
        state.operations.push(operation.clone());
        if let Some(error) = state.next_failure.take() {
            return Err(error);
        }
        if let Some(outcome) = state.next_outcome.take() {
            return map_outcome(outcome);
        }
        if let Some(index) = state
            .responses
            .iter()
            .position(|(expected, _)| expected == operation)
        {
            let (_, outcome) = state.responses.remove(index);
            return map_outcome(outcome);
        }
        if let Operation::CreateSession { session } = operation
            && let Some(unattached_devices) = state.next_unattached_devices.take()
        {
            return Ok(Outcome::Created {
                name: format!("s_{}", session.session_id),
                unattached_devices,
            });
        }
        if let Operation::ImageProgress { .. } = operation {
            return Ok(Outcome::ImageProgress {
                note: state.image_progress.clone(),
            });
        }
        let outcome = self.default_outcome(operation);
        map_outcome(outcome)
    }
}

impl BrokerPort for FakeBroker {
    fn request<'a>(
        &'a self,
        operation: Operation,
    ) -> Pin<Box<dyn Future<Output = Result<Outcome, BrokerError>> + Send + 'a>> {
        let gate = if matches!(operation, Operation::SessionImage { .. }) {
            self.lock().image_gate.clone()
        } else {
            None
        };
        Box::pin(async move {
            if let Some(notify) = gate {
                notify.notified().await;
            }
            self.answer(&operation)
        })
    }

    fn attach<'a>(
        &'a self,
        session_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<StreamConnection, BrokerError>> + Send + 'a>> {
        Box::pin(async move {
            let plan = {
                let mut state = self.lock();
                state.operations.push(Operation::AttachSession {
                    session_id: session_id.to_string(),
                });
                state.attach_calls.push(session_id.to_string());
                if let Some(error) = state.next_failure.take() {
                    return Err(error);
                }
                if let Some(error) = state.attach_failure.take() {
                    return Err(error);
                }
                state.attach_count += 1;
                state.attach_plan.clone()
            };
            let (client, mut server) = tokio::io::duplex(64 * 1024);
            let state = Arc::clone(&self.state);
            tokio::spawn(async move {
                if !plan.initial_output.is_empty() {
                    let _ = write_async_frame(
                        &mut server,
                        &StreamMessage::Output {
                            bytes: plan.initial_output,
                        },
                    )
                    .await;
                }
                if !plan.initial_error.is_empty() {
                    let _ = write_async_frame(
                        &mut server,
                        &StreamMessage::Error {
                            bytes: plan.initial_error,
                        },
                    )
                    .await;
                }
                if let Some(code) = plan.exit_immediately {
                    let _ = write_async_frame(&mut server, &StreamMessage::Exited { code }).await;
                    let _ = server.shutdown().await;
                    return;
                }
                while let Ok(Some(message)) =
                    read_async_frame::<_, StreamMessage>(&mut server).await
                {
                    if let StreamMessage::Input { bytes } = message {
                        {
                            let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
                            guard.inputs.push(bytes.clone());
                        }
                        if plan.echo
                            && write_async_frame(
                                &mut server,
                                &StreamMessage::Output {
                                    bytes: bytes.clone(),
                                },
                            )
                            .await
                            .is_err()
                        {
                            break;
                        }
                        if let Some(code) = plan.exit_on_input {
                            let _ = write_async_frame(&mut server, &StreamMessage::Exited { code })
                                .await;
                            let _ = server.shutdown().await;
                            return;
                        }
                    }
                }
            });
            Ok(StreamConnection::new(client))
        })
    }
}

async fn write_async_frame<W: AsyncWrite + Unpin, T: Serialize>(
    output: &mut W,
    message: &T,
) -> Result<(), BrokerError> {
    let payload = serde_json::to_vec(message).map_err(|error| {
        BrokerError::new(
            "broker_protocol",
            format!("the broker frame could not be encoded ({error})"),
        )
    })?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(BrokerError::new(
            "broker_protocol",
            format!(
                "the broker frame is {} bytes, over the {} byte limit",
                payload.len(),
                MAX_FRAME_BYTES
            ),
        ));
    }
    let length = u32::try_from(payload.len()).map_err(|_| {
        BrokerError::new("broker_protocol", "the broker frame is too long to encode")
    })?;
    output
        .write_all(&length.to_be_bytes())
        .await
        .map_err(|error| BrokerError::new("broker_protocol", error.to_string()))?;
    output
        .write_all(&payload)
        .await
        .map_err(|error| BrokerError::new("broker_protocol", error.to_string()))?;
    output
        .flush()
        .await
        .map_err(|error| BrokerError::new("broker_protocol", error.to_string()))
}

async fn read_async_frame<R: AsyncRead + Unpin, T: DeserializeOwned>(
    input: &mut R,
) -> Result<Option<T>, BrokerError> {
    let mut first = [0_u8; 1];
    loop {
        match input.read(&mut first).await {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => {
                return Err(BrokerError::new(
                    "broker_protocol",
                    format!("the broker frame stream could not be read ({error})"),
                ));
            }
        }
    }
    let mut rest = [0_u8; 3];
    input.read_exact(&mut rest).await.map_err(|error| {
        BrokerError::new(
            "broker_protocol",
            format!("the broker frame's length could not be read ({error})"),
        )
    })?;
    let length = u32::from_be_bytes([first[0], rest[0], rest[1], rest[2]]) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(BrokerError::new(
            "broker_protocol",
            format!(
                "the broker frame length {length} exceeds the limit of {MAX_FRAME_BYTES} bytes"
            ),
        ));
    }
    let mut payload = vec![0_u8; length];
    input.read_exact(&mut payload).await.map_err(|error| {
        BrokerError::new(
            "broker_protocol",
            format!("the broker frame payload could not be read ({error})"),
        )
    })?;
    serde_json::from_slice(&payload).map(Some).map_err(|error| {
        BrokerError::new(
            "broker_protocol",
            format!("the broker frame payload is not valid JSON ({error})"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use holosmith_core::broker_protocol::{NetworkKind, Reply, read_frame};
    use std::io::Read as _;
    use std::os::unix::net::UnixListener;

    #[test]
    fn the_default_socket_is_the_broker_socket_under_the_data_root() {
        assert_eq!(
            default_socket(Path::new("/var/lib/holosmith")),
            Path::new("/var/lib/holosmith/run/broker.sock")
        );
    }

    #[tokio::test]
    async fn a_refusal_keeps_its_code_and_sentence() {
        let fake = FakeBroker::new();
        fake.queue(Outcome::Refused {
            code: "mount_not_allowed".to_string(),
            sentence: "outside the machine roots".to_string(),
            fetch: None,
        });
        let error = fake
            .request(Operation::Ping)
            .await
            .expect_err("a refusal is an error");
        assert_eq!(error.code(), "mount_not_allowed");
        assert_eq!(error.sentence(), "outside the machine roots");
    }

    #[tokio::test]
    async fn the_fake_records_operations_and_attached_input() {
        let fake = FakeBroker::new();
        let outcome = fake
            .request(Operation::EnsureNetwork {
                network: NetworkKind::Session {
                    session_id: "0123456789abcdef".to_string(),
                },
            })
            .await
            .expect("a default ok");
        assert_eq!(outcome, Outcome::Ok);
        let connection = fake.attach("0123456789abcdef").await.expect("attached");
        let (mut reader, mut writer) = connection.into_split();
        let message = tokio::time::timeout(Duration::from_secs(2), reader.read())
            .await
            .expect("bounded")
            .expect("read")
            .expect("a message");
        assert_eq!(
            message,
            StreamMessage::Output {
                bytes: b"ready".to_vec()
            }
        );
        writer
            .write(&StreamMessage::Input {
                bytes: b"hi".to_vec(),
            })
            .await
            .expect("written");
        let echoed = tokio::time::timeout(Duration::from_secs(2), reader.read())
            .await
            .expect("bounded")
            .expect("read")
            .expect("a message");
        assert_eq!(
            echoed,
            StreamMessage::Output {
                bytes: b"hi".to_vec()
            }
        );
        assert_eq!(fake.attach_calls(), ["0123456789abcdef"]);
        assert!(
            fake.operations()
                .iter()
                .any(|operation| matches!(operation, Operation::AttachSession { .. }))
        );
        assert_eq!(fake.inputs(), [b"hi".to_vec()]);
    }

    #[tokio::test]
    async fn a_unix_broker_maps_a_reply_and_reports_a_missing_socket() {
        let dir =
            std::env::temp_dir().join(format!("holosmith-broker-client-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let socket = dir.join("broker.sock");
        let missing = UnixBroker::new(&socket);
        let error = missing
            .request(Operation::Ping)
            .await
            .expect_err("nothing is listening");
        assert_eq!(error.code(), "broker_unavailable");
        assert!(error.sentence().contains("broker.sock"), "{error}");

        let listener = UnixListener::bind(&socket).expect("bind");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut bytes = Vec::new();
            let mut buffer = [0_u8; 4096];
            let mut length = None;
            loop {
                let read = stream.read(&mut buffer).expect("read");
                if read == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..read]);
                if length.is_none() && bytes.len() >= 4 {
                    let n = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
                    length = Some(n);
                }
                if let Some(n) = length
                    && bytes.len() >= 4 + n
                {
                    break;
                }
            }
            let n = length.expect("header");
            let request: Request = serde_json::from_slice(&bytes[4..4 + n]).expect("request");
            let reply = Reply::pong(request.id);
            let payload = serde_json::to_vec(&reply).expect("reply");
            use std::io::Write;
            stream
                .write_all(&(payload.len() as u32).to_be_bytes())
                .expect("len");
            stream.write_all(&payload).expect("body");
        });
        let broker = UnixBroker::with_timeout(&socket, Duration::from_secs(2));
        assert_eq!(
            broker.request(Operation::Ping).await.expect("pong"),
            Outcome::Pong
        );
        server.join().expect("server");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_restarted_broker_is_reached_by_the_next_request() {
        let dir = std::env::temp_dir().join(format!(
            "holosmith-broker-client-restart-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let socket = dir.join("broker.sock");
        let answer_once = |path: PathBuf| {
            let listener = UnixListener::bind(&path).expect("bind");
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("accept");
                if let Ok(Some(request)) = read_frame::<_, Request>(&mut stream) {
                    let payload = serde_json::to_vec(&Reply::pong(request.id)).expect("reply");
                    use std::io::Write;
                    stream
                        .write_all(&(payload.len() as u32).to_be_bytes())
                        .expect("len");
                    stream.write_all(&payload).expect("body");
                }
            })
        };
        let broker = UnixBroker::with_timeout(&socket, Duration::from_secs(2));
        let first = answer_once(socket.clone());
        assert_eq!(
            broker.request(Operation::Ping).await.expect("first"),
            Outcome::Pong
        );
        first.join().expect("first server");
        let _ = std::fs::remove_file(&socket);
        let second = answer_once(socket.clone());
        assert_eq!(
            broker.request(Operation::Ping).await.expect("second"),
            Outcome::Pong
        );
        second.join().expect("second server");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_blocking_request_maps_a_read_timeout_to_broker_timeout() {
        let dir = std::env::temp_dir().join(format!(
            "holosmith-broker-blocking-timeout-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let socket = dir.join("broker.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        std::thread::spawn(move || {
            let (_stream, _) = listener.accept().expect("accept");
            std::thread::sleep(Duration::from_millis(500));
        });
        let broker = UnixBroker::with_timeout(&socket, Duration::from_millis(50));
        let error = broker
            .request_blocking(Operation::Ping)
            .expect_err("a silent server times out");
        assert_eq!(error.code(), "broker_timeout");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn attach_refuses_a_non_attached_success_reply() {
        let dir = std::env::temp_dir().join(format!(
            "holosmith-broker-attach-protocol-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let socket = dir.join("broker.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            if let Ok(Some(request)) = read_frame::<_, Request>(&mut stream) {
                let payload = serde_json::to_vec(&Reply {
                    id: request.id,
                    outcome: Outcome::Ok,
                })
                .expect("reply");
                use std::io::Write;
                stream
                    .write_all(&(payload.len() as u32).to_be_bytes())
                    .expect("len");
                stream.write_all(&payload).expect("body");
            }
        });
        let broker = UnixBroker::with_timeout(&socket, Duration::from_secs(2));
        let error = match broker.attach("0123456789abcdef").await {
            Ok(_) => panic!("a non-Attached reply must not become a stream"),
            Err(error) => error,
        };
        assert_eq!(error.code(), "broker_protocol");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_unix_broker_times_out_a_silent_server() {
        let dir = std::env::temp_dir().join(format!(
            "holosmith-broker-client-timeout-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let socket = dir.join("broker.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        std::thread::spawn(move || {
            let (_stream, _) = listener.accept().expect("accept");
            std::thread::sleep(Duration::from_millis(500));
        });
        let broker = UnixBroker::with_timeout(&socket, Duration::from_millis(50));
        let error = broker
            .request(Operation::Ping)
            .await
            .expect_err("a silent server times out");
        assert_eq!(error.code(), "broker_timeout");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
