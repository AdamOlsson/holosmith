//! `holosmith proxy dictation`: the fixed dictation service runtime.
//!
//! One process owns the loopback-published HTTP contract (`GET /status` and `POST /infer`) and at most one
//! `holosmith-dictation-worker` child. The feature is configuration-driven and read once at startup: disabled or a
//! missing model leaves the listener up with `available:false` and no worker; enabled with a model spawns the worker
//! once, loads the model once and keeps it loaded. A backend mismatch, worker death or inference failure fails closed:
//! no CPU fallback, no respawn, no retry. Only a config/read error or a bound-port error exits with failure.
//!
//! The service transports bytes only. It never sanitizes (the controller is authoritative), never persists audio or
//! transcript text, and every log line carries fixed metadata words and counts.

mod http;
mod worker;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::Mutex;

use holosmith_core::config::{Config, LoadError};
use holosmith_core::dictation::DictationBackend;

pub use holosmith_core::dictation::{
    CHANNELS, DictationStatus, HARD_CUT_MS, LISTEN, PORT, SAMPLE_BITS, SAMPLE_RATE_HZ,
    WHISPER_THREADS,
};

use crate::relay;
use worker::{ProcessWorkerFactory, Worker, WorkerFactory, WorkerInitKind, WorkerSpec};

/// The two service routes; exact path matches, no query string and no trailing slash.
pub const STATUS_PATH: &str = "/status";
pub const INFER_PATH: &str = "/infer";

/// Canonical 16-bit little-endian PCM sample width in bytes.
pub const BYTES_PER_SAMPLE: usize = (SAMPLE_BITS / 8) as usize;

/// Maximum PCM length for one segment: the 15 s hard cut at 16 kHz mono.
pub const MAX_PCM_SAMPLES: usize = (HARD_CUT_MS as usize / 1000) * SAMPLE_RATE_HZ as usize;
pub const MAX_PCM_BYTES: usize = MAX_PCM_SAMPLES * BYTES_PER_SAMPLE;

/// Canonical RIFF WAVE header length and maximum `/infer` request body (header + PCM).
pub const WAV_HEADER_BYTES: usize = 44;
pub const MAX_WAV_BYTES: usize = WAV_HEADER_BYTES + MAX_PCM_BYTES;

/// The fixed error codes of the controller-facing `/infer` contract.
pub const CODE_UNAVAILABLE: &str = "dictation_unavailable";
pub const CODE_BUSY: &str = "dictation_busy";
pub const CODE_BAD_AUDIO: &str = "dictation_bad_audio";
pub const CODE_TOO_LARGE: &str = "dictation_too_large";
pub const CODE_INFERENCE_FAILED: &str = "dictation_inference_failed";

/// Fixed human sentences; they never carry audio, transcript or worker diagnostics.
pub const MESSAGE_UNAVAILABLE: &str = "dictation is not available on this machine";
pub const MESSAGE_BUSY: &str = "a dictation inference is already in progress";
pub const MESSAGE_BAD_AUDIO: &str =
    "the request body is not canonical 16 kHz mono 16-bit PCM WAV audio";
pub const MESSAGE_TOO_LARGE: &str = "the request body is larger than the dictation service accepts";
pub const MESSAGE_INFERENCE_FAILED: &str = "the dictation worker failed to transcribe the audio";

/// Error codes outside the controller's `/infer` vocabulary, for routes it never calls.
pub const CODE_NOT_FOUND: &str = "not_found";
pub const CODE_METHOD_NOT_ALLOWED: &str = "method_not_allowed";
pub const MESSAGE_NOT_FOUND: &str = "the dictation service serves only GET /status and POST /infer";
pub const MESSAGE_METHOD_NOT_ALLOWED: &str =
    "the dictation service allows only GET on /status and POST on /infer";

/// Fixed worker contract: binary name, the two environment keys, and the one thread count (2, from core).
pub const WORKER_BINARY: &str = "holosmith-dictation-worker";
pub(crate) const WORKER_THREADS: u8 = WHISPER_THREADS as u8;
pub(crate) const WORKER_THREADS_ENV: &str = "HOLOSMITH_DICTATION_THREADS";
pub(crate) const WORKER_BACKEND_ENV: &str = "HOLOSMITH_DICTATION_BACKEND";

/// Startup, inference, shutdown and HTTP body bounds. All are fixed constants, not config keys.
pub const INIT_TIMEOUT: Duration = Duration::from_secs(120);
pub const INFERENCE_TIMEOUT: Duration = Duration::from_secs(120);
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
pub(crate) const BODY_TIMEOUT: Duration = Duration::from_secs(10);

/// The success payload of `POST /infer`: one object with one key, raw (unsanitized) text.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transcript {
    pub text: String,
}

/// Every non-200 response shape: `{"code":"...","message":"..."}` with fixed sentences.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// The fixed category of a startup outcome; no free-form worker text is retained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Disabled,
    ModelMissing,
    WorkerProgramNotFound,
    WorkerSpawnFailed,
    WorkerInitFailed,
    BackendMismatch {
        expected: DictationBackend,
        compiled: DictationBackend,
    },
    WorkerExited,
}

impl Reason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ModelMissing => "model-missing",
            Self::WorkerProgramNotFound => "worker-program-not-found",
            Self::WorkerSpawnFailed => "worker-spawn-failed",
            Self::WorkerInitFailed => "worker-init-failed",
            Self::BackendMismatch { .. } => "backend-mismatch",
            Self::WorkerExited => "worker-exited",
        }
    }
}

/// What the startup gate decided before the listener serves requests.
pub(crate) enum StartupOutcome {
    Disabled {
        backend: DictationBackend,
    },
    ModelMissing {
        backend: DictationBackend,
    },
    Ready {
        backend: DictationBackend,
        worker: Box<dyn Worker>,
    },
    Failed {
        backend: DictationBackend,
        reason: Reason,
    },
}

/// Read the config once, decide whether a worker starts, and report the actual/expected backend.
pub(crate) async fn startup_with(
    dictation: &holosmith_core::config::Dictation,
    model: &Path,
    factory: &dyn WorkerFactory,
) -> StartupOutcome {
    let expected = DictationBackend::from_gpu(dictation.gpu);
    if !dictation.enabled {
        return StartupOutcome::Disabled { backend: expected };
    }
    match std::fs::metadata(model) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return StartupOutcome::ModelMissing { backend: expected };
        }
        _ => {}
    }
    let spec = WorkerSpec::new(model.to_path_buf(), dictation.language.clone(), expected);
    match factory.spawn(&spec).await {
        Ok(worker) => {
            let compiled = worker.backend();
            if compiled != expected {
                drop(worker);
                StartupOutcome::Failed {
                    backend: compiled,
                    reason: Reason::BackendMismatch { expected, compiled },
                }
            } else {
                StartupOutcome::Ready {
                    backend: compiled,
                    worker,
                }
            }
        }
        Err(error) => {
            let backend = error.compiled.unwrap_or(expected);
            let reason = if backend != expected {
                Reason::BackendMismatch {
                    expected,
                    compiled: backend,
                }
            } else {
                match error.kind {
                    WorkerInitKind::ProgramNotFound => Reason::WorkerProgramNotFound,
                    WorkerInitKind::SpawnFailed => Reason::WorkerSpawnFailed,
                    WorkerInitKind::Exited => Reason::WorkerExited,
                    _ => Reason::WorkerInitFailed,
                }
            };
            StartupOutcome::Failed { backend, reason }
        }
    }
}

/// Why `POST /infer` could not produce text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TranscribeError {
    /// Disabled, model missing, init failed, or a previously failed worker.
    Unavailable,
    /// Another inference already holds the worker.
    Busy,
    /// The worker died or failed during this request; the state is now unavailable.
    WorkerFailed,
}

/// The runtime state machine behind the HTTP contract.
pub(crate) struct Dictation {
    backend: DictationBackend,
    worker: Mutex<Option<Box<dyn Worker>>>,
}

impl Dictation {
    pub(crate) fn from_startup(outcome: StartupOutcome) -> Self {
        match outcome {
            StartupOutcome::Disabled { backend } | StartupOutcome::ModelMissing { backend } => {
                Self {
                    backend,
                    worker: Mutex::new(None),
                }
            }
            StartupOutcome::Ready { backend, worker } => Self {
                backend,
                worker: Mutex::new(Some(worker)),
            },
            StartupOutcome::Failed { backend, .. } => Self {
                backend,
                worker: Mutex::new(None),
            },
        }
    }

    /// Availability is capability, not idleness: an inference in flight still answers available while the worker
    /// holds the lock. A dead worker seen while the lock is free is dropped and reported unavailable.
    pub(crate) fn status(&self) -> DictationStatus {
        let available = match self.worker.try_lock() {
            Ok(mut guard) => {
                let alive = guard.as_mut().map(|worker| worker.is_alive());
                match alive {
                    Some(true) => true,
                    Some(false) => {
                        guard.take();
                        false
                    }
                    None => false,
                }
            }
            Err(_) => true,
        };
        DictationStatus {
            available,
            backend: self.backend,
        }
    }

    pub(crate) async fn transcribe(&self, pcm: &[u8]) -> Result<String, TranscribeError> {
        self.transcribe_within(pcm, INFERENCE_TIMEOUT).await
    }

    /// The inference bound is a fixed production constant; unit tests pass a short one to exercise the timeout
    /// fail-closed branch without waiting 120 seconds.
    async fn transcribe_within(
        &self,
        pcm: &[u8],
        timeout: Duration,
    ) -> Result<String, TranscribeError> {
        let mut guard = match self.worker.try_lock() {
            Ok(guard) => guard,
            Err(_) => return Err(TranscribeError::Busy),
        };
        let dead = match guard.as_mut() {
            Some(worker) => !worker.is_alive(),
            None => return Err(TranscribeError::Unavailable),
        };
        if dead {
            guard.take();
            return Err(TranscribeError::WorkerFailed);
        }
        if pcm.is_empty() {
            return Ok(String::new());
        }
        let outcome = match guard.as_mut() {
            Some(worker) => tokio::time::timeout(timeout, worker.transcribe(pcm)).await,
            None => return Err(TranscribeError::Unavailable),
        };
        match outcome {
            Ok(Ok(text)) => Ok(text),
            Ok(Err(_)) | Err(_) => {
                guard.take();
                Err(TranscribeError::WorkerFailed)
            }
        }
    }

    pub(crate) async fn shutdown(&self) {
        let Ok(mut guard) = tokio::time::timeout(SHUTDOWN_TIMEOUT, self.worker.lock()).await else {
            return;
        };
        if let Some(mut worker) = guard.take() {
            worker.shutdown().await;
        }
    }
}

/// `holosmith proxy dictation`: bind the fixed HTTP listener, run the startup gate, serve, and stop on a signal.
pub(crate) fn run(config: Option<PathBuf>, listen: Option<String>) -> ExitCode {
    crate::logging::init();
    let config = match Config::load(config) {
        Ok(loaded) => loaded.config,
        Err(LoadError::Invalid(problems)) => {
            eprint!("{problems}");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("holosmith: proxy dictation: the config could not be read: {error}");
            return ExitCode::FAILURE;
        }
    };
    let listen_text = listen.unwrap_or_else(|| LISTEN.to_string());
    let address: std::net::SocketAddr = match listen_text.parse() {
        Ok(address) => address,
        Err(error) => {
            eprintln!(
                "holosmith: proxy dictation: {listen_text} is not an address to listen on: {error}"
            );
            return ExitCode::FAILURE;
        }
    };
    let model = config.dictation_model_path();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("holosmith: proxy dictation: cannot start a runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("holosmith: proxy dictation: cannot listen on {address}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let bound = listener.local_addr().unwrap_or(address);
        let stop = match crate::commands::StopSignal::install() {
            Ok(stop) => stop,
            Err(error) => {
                eprintln!("holosmith: proxy dictation: cannot install the signal handler: {error}");
                return ExitCode::FAILURE;
            }
        };
        let outcome = startup_with(&config.dictation, &model, &ProcessWorkerFactory).await;
        log_outcome(&outcome, &config.dictation, &model, bound);
        let state = Arc::new(Dictation::from_startup(outcome));
        let server_state = Arc::clone(&state);
        tokio::select! {
            _ = relay::serve(listener, "dictation", move |stream| {
                let state = Arc::clone(&server_state);
                async move { http::handle(stream, state).await }
            }) => {}
            _ = stop.recv() => {
                tracing::info!(
                    target: "holosmith::dictation",
                    "the dictation service was asked to stop"
                );
            }
        }
        state.shutdown().await;
        ExitCode::SUCCESS
    })
}

fn log_outcome(
    outcome: &StartupOutcome,
    dictation: &holosmith_core::config::Dictation,
    model: &Path,
    bound: std::net::SocketAddr,
) {
    match outcome {
        StartupOutcome::Disabled { backend } => tracing::info!(
            target: "holosmith::dictation",
            listen = %bound,
            enabled = dictation.enabled,
            language = %dictation.language,
            backend = backend.as_str(),
            reason = Reason::Disabled.as_str(),
            model = %model.display(),
            "the dictation service is listening without a worker"
        ),
        StartupOutcome::ModelMissing { backend } => tracing::warn!(
            target: "holosmith::dictation",
            listen = %bound,
            enabled = dictation.enabled,
            language = %dictation.language,
            backend = backend.as_str(),
            reason = Reason::ModelMissing.as_str(),
            model = %model.display(),
            "the dictation service is listening without a worker"
        ),
        StartupOutcome::Ready { backend, .. } => tracing::info!(
            target: "holosmith::dictation",
            listen = %bound,
            enabled = dictation.enabled,
            language = %dictation.language,
            backend = backend.as_str(),
            reason = "ready",
            model = %model.display(),
            "the dictation service is listening with its worker"
        ),
        StartupOutcome::Failed { backend, reason } => tracing::warn!(
            target: "holosmith::dictation",
            listen = %bound,
            enabled = dictation.enabled,
            language = %dictation.language,
            backend = backend.as_str(),
            reason = reason.as_str(),
            model = %model.display(),
            "the dictation service is listening without a worker"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation::worker::fake::{FakeWorker, FakeWorkerFactory};
    use holosmith_core::config::Dictation as DictationSection;
    use holosmith_core::dictation::DictationGpu;
    use std::fs;
    use std::net::SocketAddr;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-dictation-mod-{label}-{}",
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

    fn section(enabled: bool, gpu: DictationGpu, language: &str) -> DictationSection {
        DictationSection {
            enabled,
            language: language.to_string(),
            gpu,
        }
    }

    fn with_model(scratch: &Scratch) -> PathBuf {
        let dir = scratch.path().join("dictation");
        fs::create_dir_all(&dir).expect("the model directory is creatable");
        let model = dir.join("model.bin");
        fs::write(&model, b"stand-in model bytes").expect("the model file is writable");
        model
    }

    #[test]
    fn fixed_contract_values_derive_from_core() {
        assert_eq!(PORT, 8091);
        assert_eq!(LISTEN, "0.0.0.0:8091");
        assert_eq!(SAMPLE_RATE_HZ, 16_000);
        assert_eq!(CHANNELS, 1);
        assert_eq!(SAMPLE_BITS, 16);
        assert_eq!(BYTES_PER_SAMPLE, 2);
        assert_eq!(MAX_PCM_BYTES, 480_000);
        assert_eq!(MAX_WAV_BYTES, 480_044);
        assert_eq!(WORKER_THREADS, 2);
        assert_eq!(WORKER_BINARY, "holosmith-dictation-worker");
        assert_eq!(WORKER_THREADS_ENV, "HOLOSMITH_DICTATION_THREADS");
        assert_eq!(WORKER_BACKEND_ENV, "HOLOSMITH_DICTATION_BACKEND");
    }

    fn assert_unavailable(state: &Dictation, backend: DictationBackend) {
        let status = state.status();
        assert!(!status.available);
        assert_eq!(status.backend, backend);
    }

    #[tokio::test]
    async fn disabled_does_not_touch_the_model_or_spawn_a_worker_and_refuses_infer() {
        let scratch = Scratch::new("disabled");
        let model = scratch.path().join("no-model.bin");
        for gpu in [DictationGpu::Off, DictationGpu::Vulkan, DictationGpu::Rocm] {
            let backend = DictationBackend::from_gpu(gpu);
            let factory = FakeWorkerFactory::unused();
            let outcome = startup_with(&section(false, gpu, "en"), &model, &factory).await;
            assert!(matches!(
                &outcome,
                StartupOutcome::Disabled { backend: got } if *got == backend
            ));
            assert!(factory.calls().is_empty(), "disabled spawned a worker");
            let state = Dictation::from_startup(outcome);
            assert_unavailable(&state, backend);
            assert_eq!(
                state
                    .transcribe(&[0, 0])
                    .await
                    .expect_err("disabled refuses"),
                TranscribeError::Unavailable
            );
        }
    }

    #[tokio::test]
    async fn enabled_with_missing_model_reports_model_missing_and_never_spawns() {
        let scratch = Scratch::new("missing");
        let model = scratch.path().join("dictation").join("model.bin");
        let factory = FakeWorkerFactory::unused();
        let outcome = startup_with(
            &section(true, DictationGpu::Vulkan, "auto"),
            &model,
            &factory,
        )
        .await;
        assert!(matches!(
            &outcome,
            StartupOutcome::ModelMissing {
                backend: DictationBackend::Vulkan
            }
        ));
        assert!(factory.calls().is_empty(), "missing model spawned a worker");
        let state = Dictation::from_startup(outcome);
        assert_unavailable(&state, DictationBackend::Vulkan);
        assert_eq!(
            state
                .transcribe(&[0, 0])
                .await
                .expect_err("missing model refuses"),
            TranscribeError::Unavailable
        );
    }

    #[tokio::test]
    async fn enabled_with_present_model_spawns_once_with_fixed_spec_and_reuses_the_worker() {
        for (gpu, backend) in [
            (DictationGpu::Off, DictationBackend::Cpu),
            (DictationGpu::Vulkan, DictationBackend::Vulkan),
            (DictationGpu::Rocm, DictationBackend::Rocm),
        ] {
            let scratch = Scratch::new(&format!("ready-{}", backend.as_str()));
            let model = with_model(&scratch);
            let fake = FakeWorker::ready(backend).with_text("hello \"worker\"\n");
            let factory = FakeWorkerFactory::ready(fake.clone());
            let outcome = startup_with(&section(true, gpu, "de"), &model, &factory).await;
            assert!(matches!(
                &outcome,
                StartupOutcome::Ready { backend: got, .. } if *got == backend
            ));
            assert_eq!(
                factory.calls(),
                vec![WorkerSpec::new(model.clone(), "de".to_string(), backend)]
            );
            let state = Dictation::from_startup(outcome);
            assert_eq!(
                state.status(),
                DictationStatus {
                    available: true,
                    backend
                }
            );
            let pcm = [1u8, 2, 3, 4];
            assert_eq!(
                state.transcribe(&pcm).await.expect("text"),
                "hello \"worker\"\n"
            );
            assert_eq!(
                state.transcribe(&pcm).await.expect("text again"),
                "hello \"worker\"\n"
            );
            assert_eq!(fake.transcribe_count(), 2);
            assert_eq!(fake.received(), vec![pcm.to_vec(), pcm.to_vec()]);
            state.shutdown().await;
            assert_eq!(fake.shutdown_count(), 1);
        }
    }

    #[tokio::test]
    async fn compiled_backend_mismatch_fails_closed_without_cpu_fallback() {
        let scratch = Scratch::new("mismatch");
        let model = with_model(&scratch);
        let factory =
            FakeWorkerFactory::error(WorkerInitKind::BackendMismatch, Some(DictationBackend::Cpu));
        let outcome =
            startup_with(&section(true, DictationGpu::Vulkan, "en"), &model, &factory).await;
        match &outcome {
            StartupOutcome::Failed { backend, reason } => {
                assert_eq!(*backend, DictationBackend::Cpu);
                assert_eq!(
                    *reason,
                    Reason::BackendMismatch {
                        expected: DictationBackend::Vulkan,
                        compiled: DictationBackend::Cpu
                    }
                );
            }
            _ => panic!("expected a failed mismatch outcome"),
        }
        assert_eq!(factory.calls().len(), 1);
        let state = Dictation::from_startup(outcome);
        assert_unavailable(&state, DictationBackend::Cpu);
        assert_eq!(
            state
                .transcribe(&[0, 0])
                .await
                .expect_err("mismatch refuses"),
            TranscribeError::Unavailable
        );
    }

    #[tokio::test]
    async fn a_worker_reporting_another_backend_on_success_is_refused_and_dropped() {
        let scratch = Scratch::new("wrong-ready");
        let model = with_model(&scratch);
        let fake = FakeWorker::ready(DictationBackend::Rocm);
        let factory = FakeWorkerFactory::ready(fake.clone());
        let outcome =
            startup_with(&section(true, DictationGpu::Vulkan, "en"), &model, &factory).await;
        match &outcome {
            StartupOutcome::Failed { backend, reason } => {
                assert_eq!(*backend, DictationBackend::Rocm);
                assert_eq!(
                    *reason,
                    Reason::BackendMismatch {
                        expected: DictationBackend::Vulkan,
                        compiled: DictationBackend::Rocm
                    }
                );
            }
            _ => panic!("expected a failed mismatch outcome"),
        }
        let state = Dictation::from_startup(outcome);
        assert_unavailable(&state, DictationBackend::Rocm);
        assert_eq!(
            state
                .transcribe(&[0, 0])
                .await
                .expect_err("wrong backend refuses"),
            TranscribeError::Unavailable
        );
    }

    #[tokio::test]
    async fn spawn_and_init_failures_are_unavailable_with_compiled_or_expected_backend() {
        let scratch = Scratch::new("spawn");
        let model = with_model(&scratch);
        for (kind, compiled, expected_backend, wanted_backend, wanted_reason) in [
            (
                WorkerInitKind::ProgramNotFound,
                None,
                DictationBackend::Cpu,
                DictationBackend::Cpu,
                Reason::WorkerProgramNotFound,
            ),
            (
                WorkerInitKind::SpawnFailed,
                None,
                DictationBackend::Vulkan,
                DictationBackend::Vulkan,
                Reason::WorkerSpawnFailed,
            ),
            (
                WorkerInitKind::Timeout,
                None,
                DictationBackend::Rocm,
                DictationBackend::Rocm,
                Reason::WorkerInitFailed,
            ),
            (
                WorkerInitKind::Exited,
                None,
                DictationBackend::Cpu,
                DictationBackend::Cpu,
                Reason::WorkerExited,
            ),
            (
                WorkerInitKind::ModelLoadFailed,
                Some(DictationBackend::Rocm),
                DictationBackend::Cpu,
                DictationBackend::Rocm,
                Reason::BackendMismatch {
                    expected: DictationBackend::Cpu,
                    compiled: DictationBackend::Rocm,
                },
            ),
        ] {
            let factory = FakeWorkerFactory::error(kind, compiled);
            let gpu = match expected_backend {
                DictationBackend::Cpu => DictationGpu::Off,
                DictationBackend::Vulkan => DictationGpu::Vulkan,
                DictationBackend::Rocm => DictationGpu::Rocm,
            };
            let outcome = startup_with(&section(true, gpu, "en"), &model, &factory).await;
            match &outcome {
                StartupOutcome::Failed { backend, reason } => {
                    assert_eq!(*backend, wanted_backend, "{kind:?}");
                    assert_eq!(*reason, wanted_reason, "{kind:?}");
                }
                _ => panic!("expected failed outcome for {kind:?}"),
            }
            let state = Dictation::from_startup(outcome);
            assert_unavailable(&state, wanted_backend);
            assert_eq!(
                state
                    .transcribe(&[0, 0])
                    .await
                    .expect_err("failed startup refuses"),
                TranscribeError::Unavailable
            );
        }
    }

    #[tokio::test]
    async fn a_worker_that_dies_idle_makes_status_unavailable() {
        let fake = FakeWorker::ready(DictationBackend::Cpu);
        let state = Dictation::from_startup(StartupOutcome::Ready {
            backend: DictationBackend::Cpu,
            worker: Box::new(fake.clone()),
        });
        fake.set_alive(false);
        assert_unavailable(&state, DictationBackend::Cpu);
        assert!(!state.status().available);
    }

    #[tokio::test]
    async fn a_dead_worker_seen_by_transcribe_is_a_worker_failure_and_fails_closed() {
        let fake = FakeWorker::ready(DictationBackend::Cpu).dead();
        let state = Dictation::from_startup(StartupOutcome::Ready {
            backend: DictationBackend::Cpu,
            worker: Box::new(fake.clone()),
        });
        assert_eq!(
            state.transcribe(&[0, 0]).await.expect_err("dead worker"),
            TranscribeError::WorkerFailed
        );
        assert_unavailable(&state, DictationBackend::Cpu);
        assert_eq!(fake.transcribe_count(), 0);
        assert_eq!(
            state.transcribe(&[0, 0]).await.expect_err("already failed"),
            TranscribeError::Unavailable
        );
    }

    #[tokio::test]
    async fn an_inference_failure_fails_closed_and_never_spawns_a_replacement() {
        let fake = FakeWorker::ready(DictationBackend::Cpu).failing();
        let state = Dictation::from_startup(StartupOutcome::Ready {
            backend: DictationBackend::Cpu,
            worker: Box::new(fake.clone()),
        });
        assert_eq!(
            state.transcribe(&[1, 2]).await.expect_err("worker failure"),
            TranscribeError::WorkerFailed
        );
        assert_eq!(fake.transcribe_count(), 1);
        assert_unavailable(&state, DictationBackend::Cpu);
        assert_eq!(
            state
                .transcribe(&[1, 2])
                .await
                .expect_err("state stays failed"),
            TranscribeError::Unavailable
        );
        assert_eq!(fake.transcribe_count(), 1);
    }

    #[tokio::test]
    async fn an_inference_timeout_is_a_worker_failure_and_fails_closed_without_retry_or_respawn() {
        let fake = FakeWorker::ready(DictationBackend::Cpu).delayed(Duration::from_secs(60));
        let state = Dictation::from_startup(StartupOutcome::Ready {
            backend: DictationBackend::Cpu,
            worker: Box::new(fake.clone()),
        });
        let started = std::time::Instant::now();
        assert_eq!(
            state
                .transcribe_within(&[1, 2], Duration::from_millis(10))
                .await
                .expect_err("the delayed worker times out"),
            TranscribeError::WorkerFailed
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the timeout branch did not bound the inference"
        );
        assert_eq!(fake.transcribe_count(), 1);
        assert_unavailable(&state, DictationBackend::Cpu);
        assert_eq!(
            state
                .transcribe(&[1, 2])
                .await
                .expect_err("a timed-out worker stays unavailable"),
            TranscribeError::Unavailable
        );
        assert_eq!(
            fake.transcribe_count(),
            1,
            "the timed-out worker was retried or respawned"
        );
    }

    #[tokio::test]
    async fn empty_pcm_returns_empty_only_after_availability_is_confirmed() {
        let fake = FakeWorker::ready(DictationBackend::Vulkan);
        let state = Dictation::from_startup(StartupOutcome::Ready {
            backend: DictationBackend::Vulkan,
            worker: Box::new(fake.clone()),
        });
        assert_eq!(state.transcribe(&[]).await.expect("empty pcm"), "");
        assert_eq!(fake.transcribe_count(), 0);

        let unavailable = Dictation::from_startup(StartupOutcome::Disabled {
            backend: DictationBackend::Vulkan,
        });
        assert_eq!(
            unavailable
                .transcribe(&[])
                .await
                .expect_err("unavailable refuses even empty"),
            TranscribeError::Unavailable
        );
    }

    #[test]
    fn fixed_http_messages_and_codes_are_distinct_and_stable() {
        let addr: SocketAddr = "127.0.0.1:8091".parse().expect("an address");
        assert_eq!(addr.port(), PORT);
        for (code, message) in [
            (CODE_UNAVAILABLE, MESSAGE_UNAVAILABLE),
            (CODE_BUSY, MESSAGE_BUSY),
            (CODE_BAD_AUDIO, MESSAGE_BAD_AUDIO),
            (CODE_TOO_LARGE, MESSAGE_TOO_LARGE),
            (CODE_INFERENCE_FAILED, MESSAGE_INFERENCE_FAILED),
            (CODE_NOT_FOUND, MESSAGE_NOT_FOUND),
            (CODE_METHOD_NOT_ALLOWED, MESSAGE_METHOD_NOT_ALLOWED),
        ] {
            assert!(
                code.starts_with("dictation_")
                    || code == "not_found"
                    || code == "method_not_allowed"
            );
            assert!(!message.is_empty());
            assert!(!message.contains('\n'));
        }
    }
}
