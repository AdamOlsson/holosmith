//! Controller-side dictation: status probing, the machine-wide hold, and the streaming driver.
//!
//! The shared wire types, config mapping and sanitizer live in `holosmith_core::dictation`; this module owns only
//! the controller's client to the fixed dictation service, the one hold per process and the per-connection stream
//! policy. Nothing here writes state, events, recordings or files, and no audio or transcript is logged.

pub mod client;
pub mod session;
pub(crate) mod stream;
pub mod vad;

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use holosmith_core::config::Config;

pub use client::{DictationService, HttpDictation, encode_wav};
pub use holosmith_core::dictation::{
    DictationBackend, DictationClientFrame, DictationServerFrame, DictationStatus,
};

/// The fixed loopback address of the dictation service.
pub const DICTATION_SERVICE_ADDR: SocketAddr = SocketAddr::new(
    IpAddr::V4(Ipv4Addr::LOCALHOST),
    holosmith_core::dictation::PORT,
);

/// The largest WebSocket message a dictation stream accepts, in bytes.
pub const MAX_AUDIO_FRAME: usize = holosmith_core::dictation::MAX_AUDIO_CHUNK_BYTES;

/// The longest one hold may run before the server finalizes and closes it.
pub const MAX_HOLD: Duration = Duration::from_millis(holosmith_core::dictation::MAX_HOLD_MS);

/// How long one status probe may take.
pub const STATUS_TIMEOUT: Duration = Duration::from_secs(1);

/// How long one inference call may take.
pub const INFER_TIMEOUT: Duration = Duration::from_secs(60);

/// How long one WebSocket frame write may take.
pub const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a listening stream may go without an inbound client frame.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// The static error token sent for an unavailable dictation service.
pub const ERROR_UNAVAILABLE: &str = "unavailable";

/// The static error token sent for a failed dictation service call.
pub const ERROR_FAILED: &str = "failed";

/// The static error token sent for an invalid client text frame.
pub const ERROR_INVALID_FRAME: &str = "invalid_frame";

/// The static error token sent when a listening stream idles out.
pub const ERROR_IDLE_TIMEOUT: &str = "idle_timeout";

/// The close reason after a client stop completes.
pub const CLOSE_REASON_STOPPED: &str = "dictation stopped";

/// The close reason after the server's maximum hold expires.
pub const CLOSE_REASON_MAX_HOLD: &str = "dictation maximum hold reached";

/// The close reason after a listening stream idles out.
pub const CLOSE_REASON_IDLE_TIMEOUT: &str = "dictation idle timeout";

/// The close reason after an unavailable service failure.
pub const CLOSE_REASON_UNAVAILABLE: &str = "dictation service unavailable";

/// The close reason after a failed service call.
pub const CLOSE_REASON_FAILED: &str = "dictation service failed";

/// The close reason after an invalid client text frame.
pub const CLOSE_REASON_INVALID_FRAME: &str = "invalid dictation frame";

/// WebSocket close code for a normal completion.
pub const CLOSE_CODE_NORMAL: u16 = 1000;

/// WebSocket close code for an unsupported frame.
pub const CLOSE_CODE_UNSUPPORTED: u16 = 1003;

/// WebSocket close code for a failed connection.
pub const CLOSE_CODE_ERROR: u16 = 1011;

/// Why a dictation service call failed, with no service text retained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationError {
    Unavailable,
    Failed,
}

/// Why a stream handshake could not acquire the machine-wide hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationRefusal {
    Unavailable,
    Busy,
}

/// Timeouts used by the controller's dictation path. Production has fixed values; tests may inject shorter ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictationLimits {
    pub status_timeout: Duration,
    pub infer_timeout: Duration,
    pub max_hold: Duration,
    pub send_timeout: Duration,
    pub idle_timeout: Duration,
}

impl DictationLimits {
    pub fn production() -> Self {
        Self {
            status_timeout: STATUS_TIMEOUT,
            infer_timeout: INFER_TIMEOUT,
            max_hold: MAX_HOLD,
            send_timeout: SEND_TIMEOUT,
            idle_timeout: IDLE_TIMEOUT,
        }
    }
}

impl Default for DictationLimits {
    fn default() -> Self {
        Self::production()
    }
}

/// The controller's dictation state: config projection, service client, timeouts and the one machine-wide hold.
pub struct Dictation {
    enabled: bool,
    expected_backend: DictationBackend,
    service: Arc<dyn DictationService>,
    hold: Arc<AtomicBool>,
    limits: DictationLimits,
}

impl Dictation {
    /// Build the production handle from config, dialing the fixed service address.
    pub fn from_config(config: &Config) -> Self {
        let limits = DictationLimits::production();
        Self::with_service(
            config,
            Arc::new(HttpDictation::new(
                DICTATION_SERVICE_ADDR,
                limits.status_timeout,
                limits.infer_timeout,
            )),
            limits,
        )
    }

    /// Build a handle with an injected service and limits, used by tests.
    pub fn with_service(
        config: &Config,
        service: Arc<dyn DictationService>,
        limits: DictationLimits,
    ) -> Self {
        Self {
            enabled: config.dictation.enabled,
            expected_backend: DictationBackend::from_gpu(config.dictation.gpu),
            service,
            hold: Arc::new(AtomicBool::new(false)),
            limits,
        }
    }

    /// Probe status fresh for each request and force unavailable on a backend mismatch.
    pub async fn status(&self) -> DictationStatus {
        let expected = self.expected_backend;
        if !self.enabled {
            return DictationStatus {
                available: false,
                backend: expected,
            };
        }
        let reply =
            match tokio::time::timeout(self.limits.status_timeout, self.service.status()).await {
                Ok(result) => result,
                Err(_) => Err(DictationError::Unavailable),
            };
        match reply {
            Ok(status) if status.backend == expected => status,
            Ok(status) => DictationStatus {
                available: false,
                backend: status.backend,
            },
            Err(_) => DictationStatus {
                available: false,
                backend: expected,
            },
        }
    }

    /// Check availability, then acquire the one process-wide hold.
    pub async fn begin(&self) -> Result<DictationHold, DictationRefusal> {
        if !self.enabled {
            return Err(DictationRefusal::Unavailable);
        }
        let status = self.status().await;
        if !status.available || status.backend != self.expected_backend {
            return Err(DictationRefusal::Unavailable);
        }
        if self
            .hold
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            Ok(DictationHold {
                hold: Arc::clone(&self.hold),
            })
        } else {
            Err(DictationRefusal::Busy)
        }
    }

    pub(crate) fn service(&self) -> Arc<dyn DictationService> {
        Arc::clone(&self.service)
    }

    pub(crate) fn limits(&self) -> DictationLimits {
        self.limits
    }
}

impl Clone for Dictation {
    fn clone(&self) -> Self {
        Self {
            enabled: self.enabled,
            expected_backend: self.expected_backend,
            service: Arc::clone(&self.service),
            hold: Arc::clone(&self.hold),
            limits: self.limits,
        }
    }
}

impl fmt::Debug for Dictation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Dictation")
            .field("enabled", &self.enabled)
            .field("expected_backend", &self.expected_backend)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// The machine-wide one-hold guard, released when dropped.
pub struct DictationHold {
    hold: Arc<AtomicBool>,
}

impl Drop for DictationHold {
    fn drop(&mut self) {
        self.hold.store(false, Ordering::Release);
    }
}

impl fmt::Debug for DictationHold {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DictationHold")
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Mutex;

    use super::*;
    use holosmith_core::dictation::DictationGpu;

    enum StatusReply {
        Ok(DictationStatus),
        Err(DictationError),
    }

    struct FakeService {
        status: Mutex<StatusReply>,
        status_calls: Mutex<u32>,
    }

    impl FakeService {
        fn new(reply: StatusReply) -> Self {
            Self {
                status: Mutex::new(reply),
                status_calls: Mutex::new(0),
            }
        }

        fn calls(&self) -> u32 {
            *self
                .status_calls
                .lock()
                .expect("the fake lock is not poisoned")
        }
    }

    impl DictationService for FakeService {
        fn status<'a>(
            &'a self,
        ) -> Pin<Box<dyn Future<Output = Result<DictationStatus, DictationError>> + Send + 'a>>
        {
            Box::pin(async move {
                *self
                    .status_calls
                    .lock()
                    .expect("the fake lock is not poisoned") += 1;
                match &*self.status.lock().expect("the fake lock is not poisoned") {
                    StatusReply::Ok(status) => Ok(status.clone()),
                    StatusReply::Err(error) => Err(*error),
                }
            })
        }

        fn infer<'a>(
            &'a self,
            _wav: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<String, DictationError>> + Send + 'a>> {
            Box::pin(async { Ok(String::new()) })
        }
    }

    fn config(enabled: bool, gpu: DictationGpu) -> Config {
        let mut config = Config::default();
        config.dictation.enabled = enabled;
        config.dictation.gpu = gpu;
        config
    }

    fn limits() -> DictationLimits {
        DictationLimits {
            status_timeout: Duration::from_millis(50),
            infer_timeout: Duration::from_millis(50),
            max_hold: Duration::from_millis(100),
            send_timeout: Duration::from_millis(50),
            idle_timeout: Duration::from_millis(100),
        }
    }

    #[tokio::test]
    async fn disabled_status_answers_expected_backend_without_a_service_call() {
        let fake = Arc::new(FakeService::new(StatusReply::Ok(DictationStatus {
            available: true,
            backend: DictationBackend::Vulkan,
        })));
        let dictation = Dictation::with_service(
            &config(false, DictationGpu::Vulkan),
            Arc::clone(&fake) as Arc<dyn DictationService>,
            limits(),
        );
        assert_eq!(
            dictation.status().await,
            DictationStatus {
                available: false,
                backend: DictationBackend::Vulkan
            }
        );
        assert_eq!(fake.calls(), 0);
        assert_eq!(
            dictation.begin().await.expect_err("disabled refuses"),
            DictationRefusal::Unavailable
        );
        assert_eq!(fake.calls(), 0);
    }

    #[tokio::test]
    async fn status_reports_service_availability_and_backend_mismatch() {
        let fake = Arc::new(FakeService::new(StatusReply::Ok(DictationStatus {
            available: true,
            backend: DictationBackend::Cpu,
        })));
        let dictation = Dictation::with_service(
            &config(true, DictationGpu::Off),
            Arc::clone(&fake) as Arc<dyn DictationService>,
            limits(),
        );
        assert_eq!(
            dictation.status().await,
            DictationStatus {
                available: true,
                backend: DictationBackend::Cpu
            }
        );
        assert_eq!(fake.calls(), 1);

        let mismatched = Dictation::with_service(
            &config(true, DictationGpu::Vulkan),
            Arc::clone(&fake) as Arc<dyn DictationService>,
            limits(),
        );
        assert_eq!(
            mismatched.status().await,
            DictationStatus {
                available: false,
                backend: DictationBackend::Cpu
            }
        );
    }

    #[tokio::test]
    async fn a_service_error_or_timeout_reads_as_unavailable_for_the_expected_backend() {
        let fake = Arc::new(FakeService::new(StatusReply::Err(DictationError::Failed)));
        let dictation = Dictation::with_service(
            &config(true, DictationGpu::Rocm),
            Arc::clone(&fake) as Arc<dyn DictationService>,
            limits(),
        );
        assert_eq!(
            dictation.status().await,
            DictationStatus {
                available: false,
                backend: DictationBackend::Rocm
            }
        );
        assert_eq!(
            dictation.begin().await.expect_err("error refuses"),
            DictationRefusal::Unavailable
        );
    }

    #[tokio::test]
    async fn the_hold_is_machine_wide_and_released_on_drop() {
        let fake = Arc::new(FakeService::new(StatusReply::Ok(DictationStatus {
            available: true,
            backend: DictationBackend::Cpu,
        })));
        let dictation = Dictation::with_service(
            &config(true, DictationGpu::Off),
            fake as Arc<dyn DictationService>,
            limits(),
        );
        let hold = dictation.begin().await.expect("the first hold is acquired");
        let clone = dictation.clone();
        assert_eq!(
            clone.begin().await.expect_err("the second hold is busy"),
            DictationRefusal::Busy
        );
        drop(hold);
        let second = dictation
            .begin()
            .await
            .expect("dropping the hold releases it");
        drop(second);
    }
}
