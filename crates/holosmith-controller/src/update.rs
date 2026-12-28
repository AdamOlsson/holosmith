//! The controller's view of the ephemeral updater: its report and log files and the one broker launch request.
//!
//! The updater (its own binary, ADR-0212) writes `<data_root>/update/report.json` and `update.log`; the controller
//! only reads them and never writes the report. The fixed container name is the lock: a stale `running` report is
//! downgraded in the answer (never on disk) when the broker says the container is gone.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use holosmith_core::broker_protocol::{ExistsSubject, Operation, Outcome, UPDATER_CONTAINER_NAME};
use serde::{Deserialize, Serialize};

use crate::broker_client::BrokerPort;
use crate::clock;
use crate::http::error::ApiError;

/// The update directory under a machine's data root.
pub const DIR: &str = "update";
/// The report file the updater writes and the controller reads.
pub const REPORT_FILE: &str = "report.json";
/// The update run's log file.
pub const LOG_FILE: &str = "update.log";
/// The directory inside a session's agent directory where an update repair session's evidence lives.
pub const EVIDENCE_DIR: &str = "update";
/// The status `GET /api/update` answers when no report exists.
pub const STATUS_IDLE: &str = "idle";
/// The most log bytes `GET /api/update/log` and the sheet read.
pub const LOG_TAIL_BYTES: u64 = 64 * 1024;

/// How long a report poll waits for the broker's container check before leaving a `running` report as it is.
const EXISTENCE_TIMEOUT: Duration = Duration::from_secs(5);

/// The sentence a stale `running` report is downgraded with in the GET answer.
const STALE_RUNNING_MESSAGE: &str =
    "the updater container is gone, so it stopped without writing a result";

/// One report body as `GET /api/update` answers it; also the shape read from `report.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReport {
    pub status: String,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub previous_commit: Option<String>,
    #[serde(default)]
    pub started_at: Option<u64>,
    #[serde(default)]
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub message: Option<String>,
}

impl UpdateReport {
    /// The idle answer when no report file exists.
    pub fn idle() -> Self {
        Self {
            status: STATUS_IDLE.to_string(),
            commit: None,
            previous_commit: None,
            started_at: None,
            finished_at: None,
            message: None,
        }
    }
}

/// The update handle held in the app state.
#[derive(Debug, Clone)]
pub struct Update {
    data_root: PathBuf,
    broker: Option<Arc<dyn BrokerPort>>,
}

impl Update {
    pub fn new(data_root: PathBuf, broker: Option<Arc<dyn BrokerPort>>) -> Self {
        Self { data_root, broker }
    }

    pub fn report_path(&self) -> PathBuf {
        self.data_root.join(DIR).join(REPORT_FILE)
    }

    pub fn log_path(&self) -> PathBuf {
        self.data_root.join(DIR).join(LOG_FILE)
    }

    /// Read and parse the report file, or `None` when it is absent or unreadable.
    pub fn read_report(&self) -> Option<UpdateReport> {
        let path = self.report_path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::update",
                    path = %path.display(),
                    %error,
                    "the update report could not be read"
                );
                return None;
            }
        };
        match serde_json::from_slice::<UpdateReport>(&bytes) {
            Ok(report) => Some(report),
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::update",
                    path = %path.display(),
                    %error,
                    "the update report is not valid JSON"
                );
                None
            }
        }
    }

    /// Read at most the last [`LOG_TAIL_BYTES`] of the log, lossily decoded as UTF-8.
    pub fn read_log(&self) -> String {
        let path = self.log_path();
        read_tail(&path, LOG_TAIL_BYTES)
    }

    /// Snapshot the current report and the **full** log into `pi_home/update`.
    ///
    /// The report is the validated, already-downgraded value the repair route accepted, serialised
    /// as the compact JSON `GET /api/update` carries. A missing source log snapshots as an empty
    /// file, matching `GET /api/update/log`; any other read or write failure is returned so the
    /// caller can refuse the repair without a row or leftover directory.
    pub fn snapshot_evidence(&self, pi_home: &Path, report: &UpdateReport) -> std::io::Result<()> {
        let directory = pi_home.join(EVIDENCE_DIR);
        std::fs::create_dir_all(&directory)?;
        let report_json =
            serde_json::to_vec(report).map_err(|error| std::io::Error::other(error.to_string()))?;
        std::fs::write(directory.join(REPORT_FILE), report_json)?;
        let log = read_full_log(&self.log_path())?;
        std::fs::write(directory.join(LOG_FILE), log)?;
        Ok(())
    }

    /// `GET /api/update`: the report, or idle, with a stale `running` report downgraded in the answer only.
    pub async fn report(&self) -> UpdateReport {
        let Some(mut report) = self.read_report() else {
            return UpdateReport::idle();
        };
        if report.status != "running" {
            return report;
        }
        let Some(broker) = self.broker.clone() else {
            return report;
        };
        let operation = Operation::Exists {
            subject: ExistsSubject::Container,
            name: UPDATER_CONTAINER_NAME.to_string(),
        };
        match tokio::time::timeout(EXISTENCE_TIMEOUT, broker.request(operation)).await {
            Ok(Ok(Outcome::Exists { exists: false })) => {
                report.status = "failed".to_string();
                report.finished_at = Some(clock::unix_now().max(0) as u64);
                report.message = Some(STALE_RUNNING_MESSAGE.to_string());
                report
            }
            Ok(Ok(Outcome::Exists { exists: true })) => report,
            Ok(Ok(other)) => {
                tracing::warn!(
                    target: "holosmith::update",
                    ?other,
                    "the broker answered an unexpected outcome for the updater existence check"
                );
                report
            }
            Ok(Err(error)) => {
                tracing::warn!(
                    target: "holosmith::update",
                    sentence = %error.sentence(),
                    "the updater container state could not be checked"
                );
                report
            }
            Err(_) => {
                tracing::warn!(
                    target: "holosmith::update",
                    timeout_s = EXISTENCE_TIMEOUT.as_secs(),
                    "the updater container state check timed out"
                );
                report
            }
        }
    }

    /// `POST /api/update`: ask the broker to launch the fixed ephemeral updater.
    pub async fn trigger(&self) -> Result<(), ApiError> {
        let Some(broker) = self.broker.clone() else {
            return Err(ApiError::update_unavailable(
                "this run has no broker-backed backend, so an update cannot launch a container: run the \
                 controller with the Docker backend and the broker service up",
            ));
        };
        match broker.request(Operation::LaunchUpdater).await {
            Ok(Outcome::Started { .. }) => Ok(()),
            Ok(other) => Err(ApiError::update_unavailable(format!(
                "the broker answered {other:?} instead of starting the updater"
            ))),
            Err(error) if error.code() == "update_running" => {
                Err(ApiError::update_running(error.sentence().to_string()))
            }
            Err(error) => Err(ApiError::update_unavailable(error.sentence().to_string())),
        }
    }
}

/// Read the whole update log, with a missing file answering empty bytes.
fn read_full_log(path: &Path) -> std::io::Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn read_tail(path: &Path, limit: u64) -> String {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return String::new(),
        Err(error) => {
            tracing::warn!(
                target: "holosmith::update",
                path = %path.display(),
                %error,
                "the update log could not be opened"
            );
            return String::new();
        }
    };
    let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    let bytes = match read_tail_bytes(&mut file, length, limit) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(
                target: "holosmith::update",
                path = %path.display(),
                %error,
                "the update log could not be read"
            );
            return String::new();
        }
    };
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Read at most `limit` bytes from the tail position `length` names.
///
/// The file can grow between the metadata read and this read; `take(limit)` is what keeps the answer bounded so a
/// growing log cannot turn one response into a copy of the whole file.
fn read_tail_bytes(file: &mut std::fs::File, length: u64, limit: u64) -> std::io::Result<Vec<u8>> {
    if length > limit {
        file.seek(SeekFrom::Start(length - limit))?;
    }
    let mut bytes = Vec::new();
    file.by_ref().take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::StatusCode;
    use holosmith_core::broker_protocol::{ExistsSubject, Operation, Outcome};

    use super::*;
    use crate::broker_client::FakeBroker;
    use crate::http::error::{UPDATE_RUNNING, UPDATE_UNAVAILABLE};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-controller-update-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join("data/update")).expect("scratch update dir");
            Self(path)
        }

        fn data_root(&self) -> PathBuf {
            self.0.join("data")
        }

        fn write_report(&self, body: &str) -> PathBuf {
            let path = self.data_root().join("update/report.json");
            std::fs::write(&path, body).expect("report written");
            path
        }

        fn write_log(&self, bytes: &[u8]) -> PathBuf {
            let path = self.data_root().join("update/update.log");
            std::fs::write(&path, bytes).expect("log written");
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn report_from_file(scratch: &Scratch) -> Option<UpdateReport> {
        Update::new(scratch.data_root(), None).read_report()
    }

    #[test]
    fn idle_serialises_as_the_exact_six_key_object_with_nulls() {
        assert_eq!(
            serde_json::to_string(&UpdateReport::idle()).expect("idle serialises"),
            r#"{"status":"idle","commit":null,"previous_commit":null,"started_at":null,"finished_at":null,"message":null}"#
        );
    }

    #[test]
    fn every_status_round_trips_and_unknown_extra_keys_are_ignored() {
        let scratch = Scratch::new("round-trip");
        for (status, commit, previous, message) in [
            ("running", Some("abc1234"), Some("def5678"), None),
            ("succeeded", Some("abc1234"), Some("def5678"), Some("done")),
            ("failed", None, Some("def5678"), Some("failed")),
            (
                "rolled_back",
                Some("1111111"),
                Some("2222222"),
                Some("restored"),
            ),
        ] {
            let report = UpdateReport {
                status: status.to_string(),
                commit: commit.map(str::to_string),
                previous_commit: previous.map(str::to_string),
                started_at: Some(1_700_000_000),
                finished_at: if status == "running" {
                    None
                } else {
                    Some(1_700_000_042)
                },
                message: message.map(str::to_string),
            };
            scratch.write_report(&serde_json::to_string(&report).expect("serialises"));
            assert_eq!(report_from_file(&scratch), Some(report));
        }

        scratch.write_report(r#"{"status":"running"}"#);
        assert_eq!(
            report_from_file(&scratch),
            Some(UpdateReport {
                status: "running".to_string(),
                ..UpdateReport::idle()
            })
        );
        scratch.write_report(
            r#"{"status":"failed","commit":"abc","message":"nope","extra":{"nested":true},"other":1}"#,
        );
        assert_eq!(
            report_from_file(&scratch),
            Some(UpdateReport {
                status: "failed".to_string(),
                commit: Some("abc".to_string()),
                message: Some("nope".to_string()),
                ..UpdateReport::idle()
            })
        );
    }

    #[test]
    fn missing_or_corrupt_reports_answer_idle_and_a_missing_log_is_empty() {
        let scratch = Scratch::new("missing");
        let update = Update::new(scratch.data_root(), None);
        assert_eq!(update.read_report(), None);
        assert_eq!(update.read_log(), "");
        scratch.write_report("{not json");
        assert_eq!(update.read_report(), None);
        scratch.write_report(r#"{"commit":"abc"}"#);
        assert_eq!(update.read_report(), None);
        assert_eq!(update.read_log(), "");
    }

    #[test]
    fn the_log_read_is_bounded_to_its_tail_and_keeps_the_end() {
        let scratch = Scratch::new("tail");
        let update = Update::new(scratch.data_root(), None);
        scratch.write_log(b"line one\nline two\n");
        assert_eq!(update.read_log(), "line one\nline two\n");

        let mut body = vec![b'a'; LOG_TAIL_BYTES as usize + 2048];
        let tail = b"THE-END\n";
        let start = body.len() - tail.len();
        body[start..].copy_from_slice(tail);
        scratch.write_log(&body);
        let log = update.read_log();
        assert_eq!(log.len(), LOG_TAIL_BYTES as usize);
        assert!(log.ends_with("THE-END\n"), "{log:.20}");
        assert_eq!(
            log,
            String::from_utf8(body[body.len() - LOG_TAIL_BYTES as usize..].to_vec()).expect("utf8")
        );
    }

    #[test]
    fn the_tail_read_stays_bounded_when_the_log_grows_after_the_stat() {
        let scratch = Scratch::new("grow");
        let path = scratch.write_log(&vec![b'x'; LOG_TAIL_BYTES as usize * 2]);
        let mut file = std::fs::File::open(&path).expect("open log");
        // The stat saw only the first limit bytes, and the file is already twice that when the read happens.
        let bytes =
            read_tail_bytes(&mut file, LOG_TAIL_BYTES, LOG_TAIL_BYTES).expect("bounded tail");
        assert_eq!(bytes.len(), LOG_TAIL_BYTES as usize);
        assert!(bytes.iter().all(|byte| *byte == b'x'));
    }

    #[tokio::test]
    async fn trigger_without_a_broker_is_update_unavailable() {
        let scratch = Scratch::new("no-broker");
        let update = Update::new(scratch.data_root(), None);
        let error = update.trigger().await.expect_err("no broker");
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.body.code, UPDATE_UNAVAILABLE);
        assert!(
            error.body.message.contains("broker"),
            "{}",
            error.body.message
        );
    }

    #[tokio::test]
    async fn trigger_maps_started_update_running_and_other_refusals() {
        let scratch = Scratch::new("trigger");
        let broker = Arc::new(FakeBroker::new());
        let update = Update::new(scratch.data_root(), Some(broker.clone()));
        update.trigger().await.expect("started");
        assert!(
            broker
                .operations()
                .iter()
                .any(|operation| matches!(operation, Operation::LaunchUpdater))
        );

        let broker = Arc::new(FakeBroker::new());
        let sentence = "the updater container holosmith-updater already exists";
        broker.fail_next("update_running", sentence);
        let update = Update::new(scratch.data_root(), Some(broker));
        let error = update.trigger().await.expect_err("update running");
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.body.code, UPDATE_RUNNING);
        assert_eq!(error.body.message, sentence);

        let broker = Arc::new(FakeBroker::new());
        broker.fail_next("docker_failed", "the Docker daemon refused");
        let update = Update::new(scratch.data_root(), Some(broker));
        let error = update.trigger().await.expect_err("other refusal");
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.body.code, UPDATE_UNAVAILABLE);
        assert_eq!(error.body.message, "the Docker daemon refused");

        let broker = Arc::new(FakeBroker::new());
        broker.queue(Outcome::Ok);
        let update = Update::new(scratch.data_root(), Some(broker));
        let error = update.trigger().await.expect_err("unexpected outcome");
        assert_eq!(error.body.code, UPDATE_UNAVAILABLE);
        assert!(
            error
                .body
                .message
                .contains("instead of starting the updater"),
            "{}",
            error.body.message
        );
    }

    fn running_report(scratch: &Scratch) -> PathBuf {
        scratch.write_report(
            r#"{"status":"running","commit":"abc1234","previous_commit":"def5678","started_at":1700000000,"finished_at":null,"message":null}"#,
        )
    }

    #[tokio::test]
    async fn a_stale_running_report_is_downgraded_in_the_answer_without_writing_the_file() {
        let scratch = Scratch::new("stale");
        let path = running_report(&scratch);
        let before = std::fs::read(&path).expect("report bytes");
        let broker = Arc::new(FakeBroker::new());
        let exists = Operation::Exists {
            subject: ExistsSubject::Container,
            name: UPDATER_CONTAINER_NAME.to_string(),
        };
        broker.respond(exists.clone(), Outcome::Exists { exists: false });
        let update = Update::new(scratch.data_root(), Some(broker.clone()));
        let report = update.report().await;
        assert_eq!(report.status, "failed");
        assert_eq!(report.commit.as_deref(), Some("abc1234"));
        assert_eq!(report.previous_commit.as_deref(), Some("def5678"));
        assert_eq!(report.started_at, Some(1_700_000_000));
        assert!(report.finished_at.is_some());
        assert_eq!(report.message.as_deref(), Some(STALE_RUNNING_MESSAGE));
        assert_eq!(std::fs::read(&path).expect("report bytes"), before);
        assert!(
            broker
                .operations()
                .iter()
                .any(|operation| operation == &exists),
            "{:?}",
            broker.operations()
        );
    }

    #[test]
    fn snapshot_evidence_writes_the_report_and_the_full_log_past_the_tail_bound() {
        let scratch = Scratch::new("evidence-full");
        let update = Update::new(scratch.data_root(), None);
        let report = UpdateReport {
            status: "failed".to_string(),
            commit: Some("0123456789abcdef0123456789abcdef01234567".to_string()),
            previous_commit: Some("fedcba9876543210fedcba9876543210fedcba98".to_string()),
            started_at: Some(1_700_000_000),
            finished_at: Some(1_700_000_042),
            message: Some("boom".to_string()),
        };
        let mut log = vec![b'a'; LOG_TAIL_BYTES as usize + 4096];
        let tail_start = log.len() - 8;
        log[..9].copy_from_slice(b"THE-START");
        log[tail_start..].copy_from_slice(b"THE-END\n");
        scratch.write_log(&log);
        let pi_home = scratch.data_root().join("sessions/id/pi-home");

        update
            .snapshot_evidence(&pi_home, &report)
            .expect("evidence writes");
        let evidence = pi_home.join(EVIDENCE_DIR);
        assert_eq!(
            std::fs::read_to_string(evidence.join(REPORT_FILE)).expect("report reads"),
            serde_json::to_string(&report).expect("report serialises")
        );
        let written = std::fs::read(evidence.join(LOG_FILE)).expect("log reads");
        assert_eq!(written.len(), log.len(), "the snapshot kept only a tail");
        assert_eq!(written, log, "the snapshot changed the log bytes");
        assert!(written.len() > LOG_TAIL_BYTES as usize);
    }

    #[test]
    fn snapshot_evidence_writes_an_empty_log_when_the_source_is_missing() {
        let scratch = Scratch::new("evidence-missing-log");
        let update = Update::new(scratch.data_root(), None);
        let report = UpdateReport::idle();
        let pi_home = scratch.data_root().join("sessions/id/pi-home");

        update
            .snapshot_evidence(&pi_home, &report)
            .expect("evidence writes");
        let evidence = pi_home.join(EVIDENCE_DIR);
        assert_eq!(
            std::fs::read_to_string(evidence.join(REPORT_FILE)).expect("report reads"),
            serde_json::to_string(&report).expect("report serialises")
        );
        assert_eq!(
            std::fs::read(evidence.join(LOG_FILE)).expect("log reads"),
            Vec::<u8>::new()
        );
    }

    #[test]
    fn snapshot_evidence_returns_a_target_or_source_error() {
        let scratch = Scratch::new("evidence-error");
        let update = Update::new(scratch.data_root(), None);

        let blocked = scratch.data_root().join("blocked-home");
        std::fs::create_dir_all(&blocked).expect("home parent");
        std::fs::write(blocked.join(EVIDENCE_DIR), "not a directory").expect("blocker file");
        update
            .snapshot_evidence(&blocked, &UpdateReport::idle())
            .expect_err("a file where the evidence directory belongs is an error");

        let unreadable = Scratch::new("evidence-error-source");
        std::fs::create_dir_all(unreadable.data_root().join("update/update.log"))
            .expect("a directory named update.log");
        let update = Update::new(unreadable.data_root(), None);
        let pi_home = unreadable.data_root().join("sessions/id/pi-home");
        let source_error = update
            .snapshot_evidence(&pi_home, &UpdateReport::idle())
            .expect_err("a directory where the log belongs is an error");
        assert_ne!(source_error.kind(), std::io::ErrorKind::NotFound);
    }

    #[tokio::test]
    async fn a_running_report_stays_running_when_the_container_exists_or_the_check_fails() {
        let scratch = Scratch::new("running");
        let path = running_report(&scratch);
        let before = std::fs::read(&path).expect("report bytes");
        let exists = Operation::Exists {
            subject: ExistsSubject::Container,
            name: UPDATER_CONTAINER_NAME.to_string(),
        };

        let broker = Arc::new(FakeBroker::new());
        broker.respond(exists.clone(), Outcome::Exists { exists: true });
        let report = Update::new(scratch.data_root(), Some(broker))
            .report()
            .await;
        assert_eq!(report.status, "running");
        assert_eq!(report.finished_at, None);

        let broker = Arc::new(FakeBroker::new());
        broker.fail_next("broker_unavailable", "the broker is down");
        let report = Update::new(scratch.data_root(), Some(broker))
            .report()
            .await;
        assert_eq!(report.status, "running");
        assert_eq!(report.finished_at, None);

        let broker = Arc::new(FakeBroker::new());
        broker.fail_next(
            "docker_failed",
            "the Docker daemon could not complete the inspect container operation",
        );
        let report = Update::new(scratch.data_root(), Some(broker))
            .report()
            .await;
        assert_eq!(report.status, "running");
        assert_eq!(report.finished_at, None);
        assert_eq!(std::fs::read(&path).expect("report bytes"), before);

        let report = Update::new(scratch.data_root(), None).report().await;
        assert_eq!(report.status, "running");
        assert_eq!(std::fs::read(&path).expect("report bytes"), before);
    }
}
