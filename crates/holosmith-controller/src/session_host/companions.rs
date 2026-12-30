//! Project companions at the controller's session-lifecycle seam.
//!
//! A project's `holosmith.toml` may declare `[[companion]]` containers. Every session of that project starts all
//! declared companions after its network exists and before its agent starts; a companion start failure refuses the
//! create and rolls the partial companions back, and stop/delete/resume carry the companions with the session.
//!
//! [`Companions`] resolves the declarations from the project's host checkout and drives one [`CompanionRunner`]
//! port. [`BrokerCompanionRunner`] is the production adapter over the semantic broker socket; the in-process
//! [`FakeCompanionRunner`] records lifecycle calls for controller tests.

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use holosmith_core::broker_protocol::{CompanionRequest, Operation, Outcome};
use holosmith_core::companion::{Companion, CompanionSet};
use holosmith_core::project::name_is_valid;

use crate::backend::BackendError;
use crate::broker_client::BrokerPort;
use crate::state::sessions::Session;

/// The future one companion lifecycle call returns.
pub type CompanionFuture<'a> = Pin<Box<dyn Future<Output = Result<(), BackendError>> + Send + 'a>>;

/// The port the controller's companion lifecycle calls: start every declared companion, stop them with a session,
/// and remove them with it.
pub trait CompanionRunner: Send + Sync + fmt::Debug {
    /// Start `companions` on `session`'s network, each under its own name and alias.
    fn start<'a>(
        &'a self,
        session: &'a Session,
        companions: &'a [Companion],
    ) -> CompanionFuture<'a>;

    /// Stop every companion container belonging to `session`.
    fn stop<'a>(&'a self, session: &'a Session) -> CompanionFuture<'a>;

    /// Force-remove every companion container belonging to `session`.
    fn remove<'a>(&'a self, session: &'a Session) -> CompanionFuture<'a>;
}

/// The controller's companion lifecycle: resolve the project's declarations and drive one [`CompanionRunner`].
#[derive(Clone)]
pub struct Companions {
    runner: Arc<dyn CompanionRunner>,
    projects_root: PathBuf,
}

impl fmt::Debug for Companions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Companions")
            .field("projects_root", &self.projects_root)
            .finish_non_exhaustive()
    }
}

impl Companions {
    /// A companion lifecycle over `runner`, reading projects under `projects_root`.
    pub fn new(runner: Arc<dyn CompanionRunner>, projects_root: impl Into<PathBuf>) -> Self {
        Self {
            runner,
            projects_root: projects_root.into(),
        }
    }

    /// Resolve `session`'s project companions from its host checkout and start all of them.
    ///
    /// Starting is all-or-nothing: a runner failure removes whatever companions were started for the session and
    /// returns the error so provisioning refuses the create and rolls back the rest of its work.
    pub async fn start(&self, session: &Session) -> Result<(), BackendError> {
        if !name_is_valid(&session.project) {
            return Err(BackendError::failed(format!(
                "`{}` is not a safe project name",
                session.project
            )));
        }
        let project_root = self.projects_root.join(&session.project);
        let set = CompanionSet::of(&session.project, &project_root).map_err(|problems| {
            BackendError::failed(format!(
                "{} could not be read: {problems}",
                project_root.join(holosmith_core::project::FILE).display()
            ))
        })?;
        let companions = set.into_companions();
        if companions.is_empty() {
            return Ok(());
        }
        match self.runner.start(session, &companions).await {
            Ok(()) => Ok(()),
            Err(error) => {
                if let Err(rollback) = self.runner.remove(session).await {
                    tracing::warn!(
                        target: "holosmith::companions",
                        session = %session.id,
                        %rollback,
                        "the failed companion start's partial containers could not be removed"
                    );
                }
                Err(error)
            }
        }
    }

    /// Stop every companion belonging to `session`.
    pub async fn stop(&self, session: &Session) -> Result<(), BackendError> {
        self.runner.stop(session).await
    }

    /// Remove every companion belonging to `session`.
    pub async fn remove(&self, session: &Session) -> Result<(), BackendError> {
        self.runner.remove(session).await
    }
}

/// The production companion runner: semantic broker requests over [`BrokerPort`].
#[derive(Debug, Clone)]
pub struct BrokerCompanionRunner {
    client: Arc<dyn BrokerPort>,
}

impl BrokerCompanionRunner {
    pub fn new(client: Arc<dyn BrokerPort>) -> Self {
        Self { client }
    }
}

fn companion_request(companion: &Companion) -> CompanionRequest {
    CompanionRequest {
        name: companion.name.clone(),
        dockerfile: companion.dockerfile.clone(),
        runtime: companion
            .runtime
            .as_ref()
            .map(|runtime| runtime.as_str().to_string()),
        devices: companion
            .devices
            .iter()
            .map(|device| device.as_str().to_string())
            .collect(),
        mounts: Vec::new(),
    }
}

impl CompanionRunner for BrokerCompanionRunner {
    fn start<'a>(
        &'a self,
        session: &'a Session,
        companions: &'a [Companion],
    ) -> CompanionFuture<'a> {
        Box::pin(async move {
            for companion in companions {
                let operation = Operation::CreateCompanion {
                    session_id: session.id.clone(),
                    project: session.project.clone(),
                    companion: companion_request(companion),
                };
                match self.client.request(operation).await {
                    Ok(Outcome::Created { .. }) => {}
                    Ok(other) => {
                        return Err(BackendError::failed(format!(
                            "companion {}: the broker answered {other:?} instead of creating it",
                            companion.name
                        )));
                    }
                    Err(error) => {
                        return Err(BackendError::failed(format!(
                            "companion {}: {error}",
                            companion.name
                        )));
                    }
                }
            }
            Ok(())
        })
    }

    fn stop<'a>(&'a self, session: &'a Session) -> CompanionFuture<'a> {
        Box::pin(async move {
            let outcome = self
                .client
                .request(Operation::StopCompanions {
                    session_id: session.id.clone(),
                })
                .await
                .map_err(|error| BackendError::failed(format!("stopping companions: {error}")))?;
            match outcome {
                Outcome::Ok => Ok(()),
                other => Err(BackendError::failed(format!(
                    "the broker answered {other:?} for stopping the session's companions"
                ))),
            }
        })
    }

    fn remove<'a>(&'a self, session: &'a Session) -> CompanionFuture<'a> {
        Box::pin(async move {
            let outcome = self
                .client
                .request(Operation::RemoveCompanions {
                    session_id: session.id.clone(),
                })
                .await
                .map_err(|error| BackendError::failed(format!("removing companions: {error}")))?;
            match outcome {
                Outcome::Ok => Ok(()),
                other => Err(BackendError::failed(format!(
                    "the broker answered {other:?} for removing the session's companions"
                ))),
            }
        })
    }
}

/// One companion lifecycle call the fake adapter recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompanionCall {
    Start {
        session: String,
        companions: Vec<String>,
    },
    Stop {
        session: String,
    },
    Remove {
        session: String,
    },
}

#[derive(Debug, Default)]
struct FakeCompanionState {
    calls: Vec<CompanionCall>,
    fail_start: Option<(String, String)>,
    fail_stop: Option<String>,
    fail_remove: Option<String>,
}

/// The in-process [`CompanionRunner`] adapter for controller lifecycle tests.
#[derive(Debug, Clone, Default)]
pub struct FakeCompanionRunner {
    state: Arc<Mutex<FakeCompanionState>>,
}

impl FakeCompanionRunner {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeCompanionState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Make a start containing `companion` fail with `sentence`.
    pub fn fail_start(&self, companion: &str, sentence: &str) {
        self.lock().fail_start = Some((companion.to_string(), sentence.to_string()));
    }

    /// Make the next stop fail with `sentence`.
    pub fn fail_stop(&self, sentence: &str) {
        self.lock().fail_stop = Some(sentence.to_string());
    }

    /// Make the next remove fail with `sentence`.
    pub fn fail_remove(&self, sentence: &str) {
        self.lock().fail_remove = Some(sentence.to_string());
    }

    /// Every call this fake recorded, in order.
    pub fn calls(&self) -> Vec<CompanionCall> {
        self.lock().calls.clone()
    }
}

impl CompanionRunner for FakeCompanionRunner {
    fn start<'a>(
        &'a self,
        session: &'a Session,
        companions: &'a [Companion],
    ) -> CompanionFuture<'a> {
        Box::pin(async move {
            let names: Vec<String> = companions.iter().map(|c| c.name.clone()).collect();
            let mut state = self.lock();
            state.calls.push(CompanionCall::Start {
                session: session.id.clone(),
                companions: names.clone(),
            });
            if let Some((failed, sentence)) = &state.fail_start
                && names.iter().any(|name| name == failed)
            {
                return Err(BackendError::failed(format!(
                    "companion {failed}: {sentence}"
                )));
            }
            Ok(())
        })
    }

    fn stop<'a>(&'a self, session: &'a Session) -> CompanionFuture<'a> {
        Box::pin(async move {
            let mut state = self.lock();
            state.calls.push(CompanionCall::Stop {
                session: session.id.clone(),
            });
            if let Some(sentence) = &state.fail_stop {
                return Err(BackendError::failed(sentence.clone()));
            }
            Ok(())
        })
    }

    fn remove<'a>(&'a self, session: &'a Session) -> CompanionFuture<'a> {
        Box::pin(async move {
            let mut state = self.lock();
            state.calls.push(CompanionCall::Remove {
                session: session.id.clone(),
            });
            if let Some(sentence) = &state.fail_remove {
                return Err(BackendError::failed(sentence.clone()));
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    use crate::state::sessions::Status;

    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-controller-companions-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch");
        path
    }

    fn session(project: &str) -> Session {
        Session {
            id: "0123456789abcdef".to_string(),
            project: project.to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            worktree: String::new(),
            base_commit: None,
            status: Status::Starting,
            status_reason: None,
            status_fetch: None,
            device_notice: None,
            client_key: None,
            network: false,
            created_at: 0,
            last_active_at: 0,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        }
    }

    fn project(root: &Path, name: &str, file: &str) {
        let project = root.join(name);
        std::fs::create_dir_all(project.join("docker")).expect("project dir");
        std::fs::write(project.join("holosmith.toml"), file).expect("project file");
    }

    #[tokio::test]
    async fn start_reads_the_host_project_file_and_starts_every_companion() {
        let root = scratch("start");
        project(
            &root,
            "demo",
            "[[companion]]\nname = \"db\"\ndockerfile = \"docker/db.Dockerfile\"\n\n[[companion]]\nname = \"cache\"\ndockerfile = \"docker/cache.Dockerfile\"\nruntime = \"sysbox\"\ndevices = [\"esp32\"]\n",
        );
        let runner = FakeCompanionRunner::new();
        let companions = Companions::new(Arc::new(runner.clone()), &root);
        companions
            .start(&session("demo"))
            .await
            .expect("companions start");
        assert_eq!(
            runner.calls(),
            [CompanionCall::Start {
                session: "0123456789abcdef".to_string(),
                companions: vec!["db".to_string(), "cache".to_string()],
            }]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_project_with_no_companions_starts_nothing() {
        let root = scratch("empty");
        project(&root, "demo", "dockerfile = \"docker/Dockerfile\"\n");
        let runner = FakeCompanionRunner::new();
        let companions = Companions::new(Arc::new(runner.clone()), &root);
        companions
            .start(&session("demo"))
            .await
            .expect("no companions is success");
        assert!(runner.calls().is_empty(), "{:?}", runner.calls());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn an_invalid_project_file_refuses_before_any_companion_is_started() {
        let root = scratch("invalid");
        project(
            &root,
            "demo",
            "[[companion]]\nname = \"db\"\ndockerfile = \"../outside.Dockerfile\"\n",
        );
        let runner = FakeCompanionRunner::new();
        let companions = Companions::new(Arc::new(runner.clone()), &root);
        let error = companions
            .start(&session("demo"))
            .await
            .expect_err("an invalid project file is a refusal");
        let sentence = error.to_string();
        assert!(sentence.contains("holosmith.toml"), "{sentence}");
        assert!(sentence.contains("inside the project"), "{sentence}");
        assert!(runner.calls().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn start_failure_removes_partial_companions_and_stop_and_remove_delegate() {
        let root = scratch("rollback");
        project(
            &root,
            "demo",
            "[[companion]]\nname = \"db\"\ndockerfile = \"docker/db.Dockerfile\"\n\n[[companion]]\nname = \"cache\"\ndockerfile = \"docker/cache.Dockerfile\"\n",
        );
        let runner = FakeCompanionRunner::new();
        runner.fail_start("cache", "the daemon refused cache");
        let companions = Companions::new(Arc::new(runner.clone()), &root);
        let error = companions
            .start(&session("demo"))
            .await
            .expect_err("the second companion failed");
        assert!(error.to_string().contains("cache"), "{error}");
        assert_eq!(
            runner.calls(),
            [
                CompanionCall::Start {
                    session: "0123456789abcdef".to_string(),
                    companions: vec!["db".to_string(), "cache".to_string()],
                },
                CompanionCall::Remove {
                    session: "0123456789abcdef".to_string(),
                },
            ],
            "the failed start did not roll its partial companions back"
        );

        let runner = FakeCompanionRunner::new();
        let companions = Companions::new(Arc::new(runner.clone()), &root);
        companions.stop(&session("demo")).await.expect("stop");
        companions.remove(&session("demo")).await.expect("remove");
        assert_eq!(
            runner.calls(),
            [
                CompanionCall::Stop {
                    session: "0123456789abcdef".to_string(),
                },
                CompanionCall::Remove {
                    session: "0123456789abcdef".to_string(),
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn the_broker_adapter_sends_typed_companion_requests_and_lifecycle_operations() {
        let root = scratch("adapter");
        project(
            &root,
            "demo",
            "[[companion]]\nname = \"cache\"\ndockerfile = \"docker/cache.Dockerfile\"\nruntime = \"sysbox\"\ndevices = [\"esp32\"]\n",
        );
        let set = CompanionSet::of("demo", &root.join("demo")).expect("set");
        let listed = set.companions().to_vec();
        let fake = crate::broker_client::FakeBroker::new();
        let runner = BrokerCompanionRunner::new(Arc::new(fake.clone()));
        runner
            .start(&session("demo"), &listed)
            .await
            .expect("start");
        runner.stop(&session("demo")).await.expect("stop");
        runner.remove(&session("demo")).await.expect("remove");
        let operations = fake.operations();
        let create = operations
            .iter()
            .find_map(|operation| match operation {
                Operation::CreateCompanion {
                    project, companion, ..
                } => Some((project, companion)),
                _ => None,
            })
            .expect("CreateCompanion");
        assert_eq!(create.0, "demo");
        assert_eq!(create.1.name, "cache");
        assert_eq!(create.1.dockerfile, "docker/cache.Dockerfile");
        assert_eq!(create.1.runtime.as_deref(), Some("sysbox"));
        assert_eq!(create.1.devices, ["esp32"]);
        assert!(create.1.mounts.is_empty());
        assert!(operations.iter().any(|operation| matches!(
            operation,
            Operation::StopCompanions { session_id } if session_id == "0123456789abcdef"
        )));
        assert!(operations.iter().any(|operation| matches!(
            operation,
            Operation::RemoveCompanions { session_id } if session_id == "0123456789abcdef"
        )));
        let _ = std::fs::remove_dir_all(&root);
    }
}
