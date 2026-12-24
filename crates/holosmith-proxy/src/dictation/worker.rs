//! The dictation worker seam and the real `holosmith-dictation-worker` process adapter.
//!
//! The supervisor owns the HTTP listener and the state machine; the worker is one local child whose stdin/stdout speak
//! the line-JSON-plus-raw-PCM protocol. The [`Worker`] trait is the seam between them so the startup gate and HTTP
//! contract are tested through a fake while the process adapter is driven by a stand-in executable in the integration
//! test. No audio or transcript ever enters a log line, and every worker failure is mapped to a fixed static kind.

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;

use holosmith_core::dictation::DictationBackend;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use super::{
    INFERENCE_TIMEOUT, INIT_TIMEOUT, SHUTDOWN_TIMEOUT, WORKER_BACKEND_ENV, WORKER_BINARY,
    WORKER_THREADS, WORKER_THREADS_ENV,
};

/// The longest worker protocol line the supervisor accepts, including its newline.
pub(crate) const MAX_WORKER_LINE: usize = 64 * 1024;

/// The fixed request line for one inference, followed by exactly `bytes` raw PCM bytes.
pub(crate) fn full_request(bytes: usize) -> String {
    format!("{{\"op\":\"full\",\"bytes\":{bytes}}}\n")
}

/// The fixed shutdown request line.
pub(crate) const SHUTDOWN_REQUEST: &str = "{\"op\":\"shutdown\"}\n";

/// The fixed child argument vector: `--model <path> --language <code>`.
pub(crate) fn worker_args(spec: &WorkerSpec) -> Vec<OsString> {
    vec![
        OsString::from("--model"),
        spec.model.clone().into_os_string(),
        OsString::from("--language"),
        OsString::from(&spec.language),
    ]
}

/// The fixed child environment, applied after an empty environment: two keys and no inherited variables.
pub(crate) fn worker_env(spec: &WorkerSpec) -> Vec<(&'static str, String)> {
    vec![
        (WORKER_THREADS_ENV, spec.threads.to_string()),
        (WORKER_BACKEND_ENV, spec.backend.as_str().to_string()),
    ]
}

/// Resolve `program` to an absolute executable path before the child environment is cleared.
pub(crate) fn resolve_program(program: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if program.is_empty() {
        return None;
    }
    if program.contains('/') {
        let candidate = Path::new(program);
        let absolute = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            std::env::current_dir().ok()?.join(candidate)
        };
        return executable(&absolute).then_some(absolute);
    }
    for directory in std::env::split_paths(path?) {
        if directory.as_os_str().is_empty() {
            continue;
        }
        let candidate = directory.join(program);
        let absolute = if candidate.is_absolute() {
            candidate
        } else {
            match std::env::current_dir() {
                Ok(cwd) => cwd.join(candidate),
                Err(_) => continue,
            }
        };
        if executable(&absolute) {
            return Some(absolute);
        }
    }
    None
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// What the supervisor asks a worker to load at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerSpec {
    pub model: PathBuf,
    pub language: String,
    pub backend: DictationBackend,
    pub threads: u8,
}

impl WorkerSpec {
    pub(crate) fn new(model: PathBuf, language: String, backend: DictationBackend) -> Self {
        Self {
            model,
            language,
            backend,
            threads: WORKER_THREADS,
        }
    }
}

/// The static category of a worker startup failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkerInitKind {
    ProgramNotFound,
    SpawnFailed,
    Timeout,
    Closed,
    Exited,
    Malformed,
    BackendMismatch,
    ModelLoadFailed,
    InvalidConfig,
    WorkerError,
}

/// A startup failure plus the compiled backend the worker reported, when it reported one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerInitError {
    pub kind: WorkerInitKind,
    pub compiled: Option<DictationBackend>,
}

impl WorkerInitError {
    pub(crate) fn new(kind: WorkerInitKind, compiled: Option<DictationBackend>) -> Self {
        Self { kind, compiled }
    }
}

/// The static category of an inference failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkerError {
    Timeout,
    Closed,
    Malformed,
    Failed,
}

/// One inference's future, borrowing the worker and PCM for its lifetime.
pub(crate) type TranscribeFuture<'a> =
    Pin<Box<dyn Future<Output = Result<String, WorkerError>> + Send + 'a>>;

/// One worker shutdown's future.
pub(crate) type ShutdownFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// One worker spawn's future.
pub(crate) type SpawnFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Box<dyn Worker>, WorkerInitError>> + Send + 'a>>;

/// The worker seam: one local inference process.
pub(crate) trait Worker: Send {
    fn backend(&self) -> DictationBackend;
    fn is_alive(&mut self) -> bool;
    fn transcribe<'a>(&'a mut self, pcm: &'a [u8]) -> TranscribeFuture<'a>;
    fn shutdown<'a>(&'a mut self) -> ShutdownFuture<'a>;
}

/// The startup adapter that spawns one worker for the `dictation` mode.
pub(crate) trait WorkerFactory: Send + Sync {
    fn spawn<'a>(&'a self, spec: &'a WorkerSpec) -> SpawnFuture<'a>;
}

/// The real process factory: resolves the fixed binary name on the supervisor's `PATH`.
pub(crate) struct ProcessWorkerFactory;

impl WorkerFactory for ProcessWorkerFactory {
    fn spawn<'a>(&'a self, spec: &'a WorkerSpec) -> SpawnFuture<'a> {
        Box::pin(spawn_process(spec))
    }
}

async fn spawn_process(spec: &WorkerSpec) -> Result<Box<dyn Worker>, WorkerInitError> {
    let path = std::env::var_os("PATH");
    let program = resolve_program(WORKER_BINARY, path.as_deref())
        .ok_or_else(|| WorkerInitError::new(WorkerInitKind::ProgramNotFound, None))?;
    let mut command = Command::new(program);
    command.args(worker_args(spec));
    command.env_clear();
    for (key, value) in worker_env(spec) {
        command.env(key, value);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|_| WorkerInitError::new(WorkerInitKind::SpawnFailed, None))?;
    let stdin = match child.stdin.take() {
        Some(stdin) => stdin,
        None => {
            stop_child(&mut child).await;
            return Err(WorkerInitError::new(WorkerInitKind::SpawnFailed, None));
        }
    };
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            stop_child(&mut child).await;
            return Err(WorkerInitError::new(WorkerInitKind::SpawnFailed, None));
        }
    };
    let mut stdout = BufReader::new(stdout);
    let init = tokio::time::timeout(
        INIT_TIMEOUT,
        read_bounded_line(&mut stdout, MAX_WORKER_LINE),
    )
    .await;
    let line = match init {
        Err(_) => {
            stop_child(&mut child).await;
            return Err(WorkerInitError::new(WorkerInitKind::Timeout, None));
        }
        Ok(Err(LineError::Closed)) => {
            stop_child(&mut child).await;
            return Err(WorkerInitError::new(WorkerInitKind::Closed, None));
        }
        Ok(Err(LineError::Malformed)) => {
            stop_child(&mut child).await;
            return Err(WorkerInitError::new(WorkerInitKind::Malformed, None));
        }
        Ok(Ok(None)) => {
            stop_child(&mut child).await;
            return Err(WorkerInitError::new(WorkerInitKind::Exited, None));
        }
        Ok(Ok(Some(line))) => line,
    };
    match parse_ready(&line) {
        Ok(compiled) => {
            if compiled != spec.backend {
                stop_child(&mut child).await;
                return Err(WorkerInitError::new(
                    WorkerInitKind::BackendMismatch,
                    Some(compiled),
                ));
            }
            Ok(Box::new(ProcessWorker {
                child,
                stdin,
                stdout,
                backend: compiled,
            }))
        }
        Err(error) => {
            stop_child(&mut child).await;
            Err(error)
        }
    }
}

async fn stop_child(child: &mut Child) {
    let _ = child.start_kill();
    let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, child.wait()).await;
}

struct ProcessWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    backend: DictationBackend,
}

impl Worker for ProcessWorker {
    fn backend(&self) -> DictationBackend {
        self.backend
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn transcribe<'a>(&'a mut self, pcm: &'a [u8]) -> TranscribeFuture<'a> {
        Box::pin(async move {
            let work = async {
                self.stdin
                    .write_all(full_request(pcm.len()).as_bytes())
                    .await
                    .map_err(|_| WorkerError::Closed)?;
                self.stdin
                    .write_all(pcm)
                    .await
                    .map_err(|_| WorkerError::Closed)?;
                self.stdin.flush().await.map_err(|_| WorkerError::Closed)?;
                match read_bounded_line(&mut self.stdout, MAX_WORKER_LINE).await {
                    Ok(Some(line)) => parse_transcript(&line),
                    Ok(None) => Err(WorkerError::Closed),
                    Err(LineError::Closed) => Err(WorkerError::Closed),
                    Err(LineError::Malformed) => Err(WorkerError::Malformed),
                }
            };
            let result = match tokio::time::timeout(INFERENCE_TIMEOUT, work).await {
                Ok(result) => result,
                Err(_) => Err(WorkerError::Timeout),
            };
            if result.is_err() {
                let _ = self.child.start_kill();
                let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, self.child.wait()).await;
            }
            result
        })
    }

    fn shutdown<'a>(&'a mut self) -> ShutdownFuture<'a> {
        Box::pin(async move {
            let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, async {
                self.stdin
                    .write_all(SHUTDOWN_REQUEST.as_bytes())
                    .await
                    .map_err(|_| ())?;
                self.stdin.flush().await.map_err(|_| ())
            })
            .await;
            if tokio::time::timeout(SHUTDOWN_TIMEOUT, self.child.wait())
                .await
                .is_err()
            {
                let _ = self.child.start_kill();
                let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, self.child.wait()).await;
            }
        })
    }
}

enum LineError {
    Closed,
    Malformed,
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> Result<Option<String>, LineError> {
    let mut out = Vec::new();
    loop {
        let (chunk, found) = {
            let available = reader.fill_buf().await.map_err(|_| LineError::Closed)?;
            if available.is_empty() {
                return if out.is_empty() {
                    Ok(None)
                } else {
                    Err(LineError::Malformed)
                };
            }
            let (take, found) = match available.iter().position(|&byte| byte == b'\n') {
                Some(index) => (index + 1, true),
                None => (available.len(), false),
            };
            if out.len() + take > limit {
                return Err(LineError::Malformed);
            }
            (available[..take].to_vec(), found)
        };
        out.extend_from_slice(&chunk);
        reader.consume(chunk.len());
        if found {
            break;
        }
    }
    if out.last() == Some(&b'\n') {
        out.pop();
        if out.last() == Some(&b'\r') {
            out.pop();
        }
    }
    String::from_utf8(out)
        .map(Some)
        .map_err(|_| LineError::Malformed)
}

/// Parse the worker's startup line: `{"ok":true,"backend":"cpu"}` or a fixed error word with its compiled backend.
pub(crate) fn parse_ready(line: &str) -> Result<DictationBackend, WorkerInitError> {
    let value: serde_json::Value = serde_json::from_str(line)
        .map_err(|_| WorkerInitError::new(WorkerInitKind::Malformed, None))?;
    let object = value
        .as_object()
        .ok_or_else(|| WorkerInitError::new(WorkerInitKind::Malformed, None))?;
    for key in object.keys() {
        if !matches!(key.as_str(), "ok" | "backend" | "error") {
            return Err(WorkerInitError::new(WorkerInitKind::Malformed, None));
        }
    }
    let compiled = match object.get("backend") {
        Some(serde_json::Value::String(word)) => Some(
            DictationBackend::parse(word)
                .ok_or_else(|| WorkerInitError::new(WorkerInitKind::Malformed, None))?,
        ),
        Some(_) => {
            return Err(WorkerInitError::new(WorkerInitKind::Malformed, None));
        }
        None => None,
    };
    let ok = match object.get("ok") {
        Some(serde_json::Value::Bool(ok)) => *ok,
        _ => {
            return Err(WorkerInitError::new(WorkerInitKind::Malformed, compiled));
        }
    };
    if ok {
        if object.contains_key("error") {
            return Err(WorkerInitError::new(WorkerInitKind::Malformed, compiled));
        }
        let backend =
            compiled.ok_or_else(|| WorkerInitError::new(WorkerInitKind::Malformed, None))?;
        Ok(backend)
    } else {
        let error = match object.get("error") {
            Some(serde_json::Value::String(error)) => error.as_str(),
            _ => {
                return Err(WorkerInitError::new(WorkerInitKind::Malformed, compiled));
            }
        };
        let kind = match error {
            "backend-mismatch" => WorkerInitKind::BackendMismatch,
            "model-load-failed" => WorkerInitKind::ModelLoadFailed,
            "invalid-config" => WorkerInitKind::InvalidConfig,
            _ => WorkerInitKind::WorkerError,
        };
        Err(WorkerInitError::new(kind, compiled))
    }
}

/// Parse one inference reply: `{"ok":true,"text":"..."}` or `{"ok":false,"error":"..."}`.
pub(crate) fn parse_transcript(line: &str) -> Result<String, WorkerError> {
    let value: serde_json::Value =
        serde_json::from_str(line).map_err(|_| WorkerError::Malformed)?;
    let object = value.as_object().ok_or(WorkerError::Malformed)?;
    let ok = match object.get("ok") {
        Some(serde_json::Value::Bool(ok)) => *ok,
        _ => return Err(WorkerError::Malformed),
    };
    if ok {
        if object.len() != 2 || !object.contains_key("text") {
            return Err(WorkerError::Malformed);
        }
        let text = match object.get("text") {
            Some(serde_json::Value::String(text)) => text,
            _ => return Err(WorkerError::Malformed),
        };
        Ok(text.clone())
    } else {
        if object.len() != 2 || !matches!(object.get("error"), Some(serde_json::Value::String(_))) {
            return Err(WorkerError::Malformed);
        }
        Err(WorkerError::Failed)
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::Notify;

    #[derive(Clone)]
    pub(crate) struct FakeWorker {
        pub backend: DictationBackend,
        pub alive: Arc<AtomicBool>,
        pub text: Arc<Mutex<String>>,
        pub fail: Arc<AtomicBool>,
        pub received_pcm: Arc<Mutex<Vec<Vec<u8>>>>,
        pub transcribe_calls: Arc<AtomicUsize>,
        pub shutdown_calls: Arc<AtomicUsize>,
        pub enter: Option<Arc<Notify>>,
        pub release: Option<Arc<Notify>>,
        pub delay: Option<Duration>,
    }

    impl FakeWorker {
        pub(crate) fn ready(backend: DictationBackend) -> Self {
            Self {
                backend,
                alive: Arc::new(AtomicBool::new(true)),
                text: Arc::new(Mutex::new("hello dictation".to_string())),
                fail: Arc::new(AtomicBool::new(false)),
                received_pcm: Arc::new(Mutex::new(Vec::new())),
                transcribe_calls: Arc::new(AtomicUsize::new(0)),
                shutdown_calls: Arc::new(AtomicUsize::new(0)),
                enter: None,
                release: None,
                delay: None,
            }
        }

        pub(crate) fn with_text(self, text: &str) -> Self {
            *self.text.lock().expect("the fake text lock") = text.to_string();
            self
        }

        pub(crate) fn failing(self) -> Self {
            self.fail.store(true, Ordering::SeqCst);
            self
        }

        pub(crate) fn delayed(self, delay: Duration) -> Self {
            Self {
                delay: Some(delay),
                ..self
            }
        }

        pub(crate) fn dead(self) -> Self {
            self.alive.store(false, Ordering::SeqCst);
            self
        }

        pub(crate) fn gated(self, enter: Arc<Notify>, release: Arc<Notify>) -> Self {
            Self {
                enter: Some(enter),
                release: Some(release),
                ..self
            }
        }

        pub(crate) fn set_alive(&self, alive: bool) {
            self.alive.store(alive, Ordering::SeqCst);
        }

        pub(crate) fn received(&self) -> Vec<Vec<u8>> {
            self.received_pcm.lock().expect("the fake pcm lock").clone()
        }

        pub(crate) fn transcribe_count(&self) -> usize {
            self.transcribe_calls.load(Ordering::SeqCst)
        }

        pub(crate) fn shutdown_count(&self) -> usize {
            self.shutdown_calls.load(Ordering::SeqCst)
        }
    }

    impl Worker for FakeWorker {
        fn backend(&self) -> DictationBackend {
            self.backend
        }

        fn is_alive(&mut self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }

        fn transcribe<'a>(&'a mut self, pcm: &'a [u8]) -> TranscribeFuture<'a> {
            Box::pin(async move {
                self.transcribe_calls.fetch_add(1, Ordering::SeqCst);
                if let Some(enter) = &self.enter {
                    enter.notify_one();
                }
                if let Some(release) = &self.release {
                    release.notified().await;
                }
                if let Some(delay) = self.delay {
                    tokio::time::sleep(delay).await;
                }
                self.received_pcm
                    .lock()
                    .expect("the fake pcm lock")
                    .push(pcm.to_vec());
                if self.fail.load(Ordering::SeqCst) {
                    Err(WorkerError::Failed)
                } else {
                    Ok(self.text.lock().expect("the fake text lock").clone())
                }
            })
        }

        fn shutdown<'a>(&'a mut self) -> ShutdownFuture<'a> {
            Box::pin(async move {
                self.shutdown_calls.fetch_add(1, Ordering::SeqCst);
                self.alive.store(false, Ordering::SeqCst);
            })
        }
    }

    pub(crate) struct FakeWorkerFactory {
        calls: Arc<Mutex<Vec<WorkerSpec>>>,
        outcome: Mutex<Option<Result<Box<dyn Worker>, WorkerInitError>>>,
    }

    impl FakeWorkerFactory {
        fn with_outcome(outcome: Result<Box<dyn Worker>, WorkerInitError>) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                outcome: Mutex::new(Some(outcome)),
            }
        }

        pub(crate) fn ready(worker: FakeWorker) -> Self {
            Self::with_outcome(Ok(Box::new(worker)))
        }

        pub(crate) fn error(kind: WorkerInitKind, compiled: Option<DictationBackend>) -> Self {
            Self::with_outcome(Err(WorkerInitError::new(kind, compiled)))
        }

        pub(crate) fn unused() -> Self {
            Self::with_outcome(Err(WorkerInitError::new(WorkerInitKind::WorkerError, None)))
        }

        pub(crate) fn calls(&self) -> Vec<WorkerSpec> {
            self.calls.lock().expect("the fake call lock").clone()
        }
    }

    impl WorkerFactory for FakeWorkerFactory {
        fn spawn<'a>(&'a self, spec: &'a WorkerSpec) -> SpawnFuture<'a> {
            let spec = spec.clone();
            Box::pin(async move {
                self.calls.lock().expect("the fake call lock").push(spec);
                match self.outcome.lock().expect("the fake outcome lock").take() {
                    Some(outcome) => outcome,
                    None => Err(WorkerInitError::new(WorkerInitKind::WorkerError, None)),
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use holosmith_core::dictation::DictationBackend;
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-dictation-worker-{label}-{}",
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

    fn executable(path: &Path, text: &str) {
        fs::write(path, text).expect("the script is writable");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("the script is executable");
    }

    fn spec() -> WorkerSpec {
        WorkerSpec::new(
            PathBuf::from("/var/lib/holosmith/data/dictation/model.bin"),
            "auto".to_string(),
            DictationBackend::Cpu,
        )
    }

    #[test]
    fn resolve_program_finds_an_executable_on_path_and_misses_absent_or_non_executable() {
        let scratch = Scratch::new("resolve");
        let bin = scratch.path().join("bin");
        fs::create_dir_all(&bin).expect("the bin directory is creatable");
        let tool = bin.join("holosmith-dictation-worker");
        executable(&tool, "#!/bin/sh\nexit 0\n");
        let path = OsString::from(bin.clone());
        assert_eq!(
            resolve_program("holosmith-dictation-worker", Some(path.as_os_str())),
            Some(tool)
        );
        assert_eq!(
            resolve_program("nothing-here", Some(path.as_os_str())),
            None
        );
        assert_eq!(resolve_program("holosmith-dictation-worker", None), None);

        let plain = scratch.path().join("not-executable");
        fs::write(&plain, b"text").expect("the plain file is writable");
        let plain_dir = scratch.path().join("plain-bin");
        fs::create_dir_all(&plain_dir).expect("the plain bin directory is creatable");
        fs::rename(&plain, plain_dir.join("holosmith-dictation-worker"))
            .expect("the plain file moves");
        let plain_path = OsString::from(plain_dir.clone());
        assert_eq!(
            resolve_program("holosmith-dictation-worker", Some(plain_path.as_os_str())),
            None
        );
    }

    #[test]
    fn resolve_program_accepts_an_absolute_executable_path() {
        let scratch = Scratch::new("absolute");
        let tool = scratch.path().join("worker");
        executable(&tool, "#!/bin/sh\nexit 0\n");
        assert_eq!(
            resolve_program(tool.to_str().expect("utf-8 path"), None),
            Some(tool)
        );
        assert_eq!(
            resolve_program(
                scratch.path().join("missing").to_str().expect("utf-8 path"),
                None
            ),
            None
        );
    }

    #[test]
    fn worker_args_are_exactly_model_and_language() {
        let args = worker_args(&spec());
        assert_eq!(
            args,
            vec![
                OsString::from("--model"),
                OsString::from("/var/lib/holosmith/data/dictation/model.bin"),
                OsString::from("--language"),
                OsString::from("auto"),
            ]
        );
        assert_eq!(args.len(), 4);
    }

    #[test]
    fn worker_env_is_exactly_two_fixed_variables_for_every_backend() {
        for backend in DictationBackend::ALL {
            let spec = WorkerSpec::new(PathBuf::from("/model.bin"), "en".to_string(), backend);
            assert_eq!(
                worker_env(&spec),
                vec![
                    ("HOLOSMITH_DICTATION_THREADS", "2".to_string()),
                    ("HOLOSMITH_DICTATION_BACKEND", backend.as_str().to_string(),),
                ]
            );
            assert_eq!(spec.threads, 2);
            assert_eq!(
                spec.threads,
                holosmith_core::dictation::WHISPER_THREADS as u8
            );
        }
    }

    #[test]
    fn request_lines_are_exact_protocol_frames() {
        assert_eq!(full_request(4), "{\"op\":\"full\",\"bytes\":4}\n");
        assert_eq!(
            full_request(480_000),
            "{\"op\":\"full\",\"bytes\":480000}\n"
        );
        assert_eq!(SHUTDOWN_REQUEST, "{\"op\":\"shutdown\"}\n");
    }

    #[test]
    fn parse_ready_accepts_each_reported_backend() {
        for backend in DictationBackend::ALL {
            let line = format!("{{\"ok\":true,\"backend\":\"{}\"}}", backend.as_str());
            assert_eq!(parse_ready(&line), Ok(backend));
        }
    }

    #[test]
    fn parse_ready_refuses_malformed_unknown_and_error_lines_while_preserving_compiled_backend() {
        for (line, expected_kind, compiled) in [
            (
                "{\"ok\":false,\"backend\":\"cpu\",\"error\":\"backend-mismatch\"}",
                WorkerInitKind::BackendMismatch,
                Some(DictationBackend::Cpu),
            ),
            (
                "{\"ok\":false,\"backend\":\"vulkan\",\"error\":\"model-load-failed\"}",
                WorkerInitKind::ModelLoadFailed,
                Some(DictationBackend::Vulkan),
            ),
            (
                "{\"ok\":false,\"backend\":\"rocm\",\"error\":\"invalid-config\"}",
                WorkerInitKind::InvalidConfig,
                Some(DictationBackend::Rocm),
            ),
            (
                "{\"ok\":false,\"backend\":\"cpu\",\"error\":\"something-else\"}",
                WorkerInitKind::WorkerError,
                Some(DictationBackend::Cpu),
            ),
            (
                "{\"ok\":false,\"error\":\"backend-mismatch\"}",
                WorkerInitKind::BackendMismatch,
                None,
            ),
        ] {
            let error = parse_ready(line).expect_err("an error reply is refused");
            assert_eq!(error.kind, expected_kind, "{line}");
            assert_eq!(error.compiled, compiled, "{line}");
        }

        for line in [
            "",
            "not json",
            "[]",
            "{\"ok\":true}",
            "{\"ok\":true,\"backend\":\"metal\"}",
            "{\"ok\":true,\"backend\":\"cpu\",\"error\":\"x\"}",
            "{\"ok\":true,\"backend\":\"cpu\",\"extra\":1}",
            "{\"ok\":\"yes\",\"backend\":\"cpu\"}",
            "{\"ok\":false}",
            "{\"ok\":false,\"backend\":\"cpu\"}",
            "{\"ok\":false,\"backend\":\"metal\",\"error\":\"x\"}",
            "{\"ok\":false,\"error\":5}",
        ] {
            let error = parse_ready(line).expect_err("a malformed line is refused");
            assert_eq!(error.kind, WorkerInitKind::Malformed, "{line}");
        }
    }

    #[test]
    fn parse_transcript_accepts_escaped_and_empty_text_and_refuses_bad_shapes() {
        assert_eq!(
            parse_transcript("{\"ok\":true,\"text\":\"hello \\\"world\\\"\\nline\"}")
                .expect("escaped text parses"),
            "hello \"world\"\nline"
        );
        assert_eq!(
            parse_transcript("{\"ok\":true,\"text\":\"\"}").expect("empty text parses"),
            ""
        );
        assert_eq!(
            parse_transcript("{\"ok\":true,\"text\":\"café\"}").expect("unicode text parses"),
            "café"
        );
        let error = parse_transcript("{\"ok\":false,\"error\":\"inference-failed\"}")
            .expect_err("a worker error is an error");
        assert_eq!(error, WorkerError::Failed);
        let error = parse_transcript("{\"ok\":false,\"error\":\"bad-request\"}")
            .expect_err("a bad request is an error");
        assert_eq!(error, WorkerError::Failed);
        for line in [
            "",
            "not json",
            "[]",
            "{\"ok\":true}",
            "{\"ok\":true,\"text\":5}",
            "{\"ok\":true,\"text\":\"x\",\"extra\":1}",
            "{\"ok\":true,\"text\":\"x\",\"error\":\"y\"}",
            "{\"ok\":false}",
            "{\"ok\":false,\"error\":5}",
            "{\"ok\":false,\"error\":\"x\",\"text\":\"y\"}",
            "{\"ok\":\"yes\",\"text\":\"x\"}",
        ] {
            assert_eq!(
                parse_transcript(line).expect_err("malformed transcript lines are refused"),
                WorkerError::Malformed,
                "{line}"
            );
        }
    }
}
