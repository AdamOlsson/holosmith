//! The controller's Retrospective: archive selection, deterministic metrics, coverage ledger, reports, prompt
//! rendering and the one in-memory run state (ADR-0211).
//!
//! The controller is the only writer of `<data>/retrospect/` and talks only to the broker for the container run;
//! a missing/unfinished file retries incrementally and a complete file is not analyzed again.

pub mod ledger;
pub mod parser;
pub mod prompt;
pub mod reports;
pub mod run;
pub mod scan;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use holosmith_core::broker_protocol::{Operation, Outcome};
use holosmith_core::retrospect as shared;

use crate::broker_client::BrokerPort;
use crate::http::error::ApiError;
use holosmith_core::config::Agent;

pub use ledger::{
    CappedPartial, CoverageEntry, CoverageError, CoverageSidecar, CoverageStatus, FileKey, Ledger,
    LedgerError,
};
pub use reports::{ReportError, ReportSummary};
pub use scan::{ArchiveFile, ScanError};

/// The Retrospective's in-memory run state: whether a run is in progress and the last runtime failure sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStatus {
    pub running: bool,
    pub error: Option<String>,
}

#[derive(Debug)]
struct RunState {
    running: bool,
    error: Option<String>,
}

/// What one trigger answered.
#[derive(Debug, Clone)]
pub enum TriggerOutcome {
    Started,
    NothingNew,
    Failed(ApiError),
}

/// The Retrospective handle held in the app state.
#[derive(Debug, Clone)]
pub struct Retrospective {
    data_root: PathBuf,
    projects_root: PathBuf,
    broker: Option<Arc<dyn BrokerPort>>,
    state: Arc<Mutex<RunState>>,
    agent: Agent,
}

impl Retrospective {
    pub fn new(
        data_root: PathBuf,
        projects_root: PathBuf,
        broker: Option<Arc<dyn BrokerPort>>,
    ) -> Self {
        Self {
            data_root,
            projects_root,
            broker,
            state: Arc::new(Mutex::new(RunState {
                running: false,
                error: None,
            })),
            agent: Agent::default(),
        }
    }

    /// Give the handle the machine's `[agent]` resource sources, so a Retrospective run gets the same host
    /// directories read-only and the built-in global append.
    pub fn with_agent(mut self, agent: Agent) -> Self {
        self.agent = agent;
        self
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, RunState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn status(&self) -> RunStatus {
        let state = self.lock_state();
        RunStatus {
            running: state.running,
            error: state.error.clone(),
        }
    }

    pub fn reports(&self) -> Vec<ReportSummary> {
        reports::list_current(&self.data_root, shared::REPORTS_KEEP)
    }

    pub fn report(&self, stamp: &str) -> Result<String, ReportError> {
        reports::read_current(&self.data_root, stamp)
    }

    /// Validate preconditions and launch one background run when at least one file needs analysis.
    pub async fn trigger(&self) -> TriggerOutcome {
        {
            let mut state = self.lock_state();
            if state.running {
                return TriggerOutcome::Failed(ApiError::retrospect_running());
            }
            state.running = true;
        }
        let Some(broker) = self.broker.clone() else {
            self.rollback();
            return TriggerOutcome::Failed(ApiError::retrospect_unavailable(
                "this run has no broker-backed backend, so a Retrospective cannot start a container: run the \
                 controller with the Docker backend and the broker service up",
            ));
        };
        let repo = shared::repo(&self.projects_root);
        if !repo.is_dir() {
            self.rollback();
            return TriggerOutcome::Failed(ApiError::retrospect_unavailable(format!(
                "the Holosmith checkout {} is not a directory, so a Retrospective has no repository to read: \
                 place the Holosmith project there and try again",
                repo.display()
            )));
        }
        let archive_root = shared::corpus_root(&self.data_root);
        if !archive_root.is_dir() {
            self.rollback();
            return TriggerOutcome::Failed(ApiError::retrospect_unavailable(format!(
                "the archived session corpus {} is not a directory, so a Retrospective has nothing to read: \
                 delete a Holosmith session to create it and try again",
                archive_root.display()
            )));
        }
        let store = crate::key::Store::from_data_root(&self.data_root);
        let secrets = match store.load() {
            Ok(secrets) => secrets,
            Err(error) => {
                self.rollback();
                return TriggerOutcome::Failed(ApiError::retrospect_unavailable(format!(
                    "the key store {} could not be read ({error}): repair or remove it and try again",
                    store.path().display()
                )));
            }
        };
        if !secrets.providers.contains_key(shared::PROVIDER) {
            self.rollback();
            return TriggerOutcome::Failed(ApiError::retrospect_unavailable(format!(
                "this machine holds no provider key for `{}`, which the Retrospective's fixed model needs: \
                 run `holosmith key set {}` and try again",
                shared::PROVIDER,
                shared::PROVIDER
            )));
        }
        let mut ledger = match Ledger::load(&self.data_root) {
            Ok(ledger) => ledger,
            Err(error) => {
                self.rollback();
                return TriggerOutcome::Failed(ApiError::retrospect_unavailable(error.to_string()));
            }
        };
        let files = match scan::scan(&self.data_root) {
            Ok(files) => files,
            Err(ScanError::MissingArchive(path)) => {
                self.rollback();
                return TriggerOutcome::Failed(ApiError::retrospect_unavailable(format!(
                    "the archived session corpus {} is not a directory, so a Retrospective has nothing to \
                     read: delete a Holosmith session to create it and try again",
                    path.display()
                )));
            }
            Err(error) => {
                self.rollback();
                return TriggerOutcome::Failed(ApiError::retrospect_unavailable(error.to_string()));
            }
        };
        ledger.prune(&files);
        let selection = ledger.select(&files);
        if selection.selected.is_empty() {
            let mut state = self.lock_state();
            state.running = false;
            return TriggerOutcome::NothingNew;
        }
        let selected: Vec<ArchiveFile> = selection.selected.into_iter().cloned().collect();
        let capped_partial = selection.capped_partial;
        {
            let mut state = self.lock_state();
            state.error = None;
        }
        let this = self.clone();
        tokio::spawn(async move {
            run::execute(this, broker, selected, ledger, capped_partial).await;
        });
        TriggerOutcome::Started
    }

    fn rollback(&self) {
        let mut state = self.lock_state();
        state.running = false;
    }

    fn finish_success(&self) {
        let mut state = self.lock_state();
        state.running = false;
        state.error = None;
    }

    fn finish_failure(&self, sentence: String) {
        let mut state = self.lock_state();
        state.running = false;
        state.error = Some(sentence);
    }

    /// Remove leftover staging and container resources from a previous process, best effort.
    ///
    /// The in-memory state is fresh on boot by construction; this never touches reports, the archive or the
    /// coverage ledger.
    pub async fn cleanup_at_boot(&self) {
        let staging = shared::staging(&self.data_root);
        match std::fs::remove_dir_all(&staging) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(
                target: "holosmith::retrospect",
                path = %staging.display(),
                %error,
                "leftover Retrospective staging could not be removed at boot"
            ),
        }
        let store = crate::key::Store::from_data_root(&self.data_root);
        if let Err(error) = store.revoke(shared::KEY_ID) {
            tracing::warn!(
                target: "holosmith::retrospect",
                %error,
                "a leftover Retrospective dummy key could not be revoked at boot"
            );
        }
        if let Some(broker) = self.broker.clone() {
            match tokio::time::timeout(
                Duration::from_secs(10),
                broker.request(Operation::CleanupRetrospect),
            )
            .await
            {
                Ok(Ok(Outcome::Ok)) => {}
                Ok(Ok(other)) => tracing::warn!(
                    target: "holosmith::retrospect",
                    ?other,
                    "the broker answered an unexpected outcome for Retrospective boot cleanup"
                ),
                Ok(Err(error)) => tracing::warn!(
                    target: "holosmith::retrospect",
                    sentence = %error.sentence(),
                    "Retrospective boot cleanup was refused by the broker"
                ),
                Err(_) => tracing::warn!(
                    target: "holosmith::retrospect",
                    "Retrospective boot cleanup timed out after 10s"
                ),
            }
        }
    }
}
