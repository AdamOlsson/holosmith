//! The one way a session's container is stopped (spec item 6).
//!
//! Four policies stop a container — the create's eviction, the idle stop, the abort ladder's
//! second rung and the drain — and every one of them must record the same fact first: **this
//! stop was ours**. Spec item 6 makes that flag the whole of the exit classification's first case
//! ("Exit with the flag set means `stopped`"), and a classification that read a flag nobody wrote would
//! call every policy stop a crash.
//!
//! So the write and the call live together, in one routine, for the same reason the abort ladder lives in
//! one routine: four copies of "set the flag, then stop" is three copies a test cannot see, and the one
//! that is forgotten is the one that turns an eviction into an `error` row.
//!
//! **Why the flag is the server's and not the backend's.** A backend may emit frames but may not write a
//! row (ADR-0019), and the flag is a row's column ([`crate::state::sessions::repository`]). The caller therefore
//! records it and hands the backend a stop that has already been announced — which is also the order
//! every caller already uses for the *state*: the row moves before the container does (ADR-0020).
//!
//! A flag write that fails is logged and does not stop the stop. The policy asked for a container to be
//! stopped, and a row write that failed is not a reason to keep a runaway session alive; the price is a
//! misclassified exit, and the log line is what an operator has to go on.

use std::sync::{Arc, Mutex, PoisonError};

use crate::backend::{BackendError, Backends, SessionBackend};
use crate::state::db::Database;
use crate::state::sessions::Session;

/// Records that a stop was expected, then asks the backend to stop the container.
///
/// `Clone` for the same reason [`crate::session_host::provisioner::Provisioner`] is: a policy hands one to a task of
/// its own, because a stop must not make an answer wait (spec item 7).
#[derive(Debug, Clone)]
pub struct Stopper {
    backend: Backends,
    database: Arc<Mutex<Database>>,
}

impl Stopper {
    pub fn new(backend: Backends, database: Arc<Mutex<Database>>) -> Self {
        Self { backend, database }
    }

    /// Stop `session`'s container, having first recorded that this stop was the server's.
    ///
    /// The write comes **before** the call, and that order is the story's first acceptance bullet: an
    /// exit that arrives while the stop is in flight must already find the flag set. The lock is taken
    /// and released in its own scope, so it is never held across the backend's `.await` (the guard is not
    /// `Send`, and the compiler enforces it — ADR-0012/ADR-0013).
    ///
    /// A backend that answers `Err` still has the flag set: the container may be gone or wedged, and the
    /// exit that follows either way is one we asked for. Only a *row* failure is logged here — the
    /// backend's failure is the caller's to report, exactly as it was before this routine existed.
    pub async fn stop(&self, session: &Session) -> Result<(), BackendError> {
        self.record(session);
        self.backend.stop(session).await
    }

    /// The flag write, on its own so the synchronous scope is visible: no `await` inside it, and no
    /// early return, because the stop happens whether or not the row could be told about it.
    fn record(&self, session: &Session) {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = database.sessions().set_expected_stop(&session.id, true) {
            tracing::warn!(
                target: "holosmith::stop",
                session = %session.id,
                %error,
                "the expected-stop flag was not written; the stop goes ahead"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Backends, BrokerBackend};
    use crate::broker_client::FakeBroker;
    use crate::container::ContainerSettings;
    use crate::state::db::{Database, OpenOptions};
    use crate::state::sessions::{NewSession, Status};
    use holosmith_core::broker_protocol::{Operation, Outcome};
    use std::sync::Arc;

    #[tokio::test]
    async fn stopping_adopts_the_worktree_owner_through_the_broker() {
        let directory = crate::sql::guard::TempDir::new("stop-adopts-owner");
        let root = directory.path();
        std::fs::create_dir_all(root.join("data")).expect("data root");
        std::fs::create_dir_all(root.join("projects")).expect("projects root");
        let database = Arc::new(Mutex::new(
            Database::open(
                &root.join("app.db"),
                OpenOptions::default(),
                crate::clock::unix_now(),
            )
            .expect("a database opens"),
        ));
        let session = database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: None,
                    base_commit: None,
                },
                crate::clock::unix_now(),
            )
            .expect("a session is creatable");
        let fake = FakeBroker::new();
        let backend = BrokerBackend::for_test(
            ContainerSettings::at(root.join("projects"), root.join("data")),
            Arc::new(fake.clone()),
        );
        let stopper = Stopper::new(Backends::broker(backend), Arc::clone(&database));
        let stopped = Session {
            status: Status::Idle,
            ..session
        };
        stopper.stop(&stopped).await.expect("the stop works");
        let operations = fake.operations();
        let stop_at = operations
            .iter()
            .position(|operation| matches!(operation, Operation::StopSession { .. }))
            .expect("the stop reached the broker");
        let adopt_at = operations
            .iter()
            .position(|operation| matches!(operation, Operation::AdoptWorktree { .. }))
            .expect("the stop adopted the worktree owner");
        assert!(
            stop_at < adopt_at,
            "adoption must follow the stop: {operations:?}"
        );
    }

    #[tokio::test]
    async fn a_failed_adoption_is_logged_and_does_not_fail_the_stop() {
        let directory = crate::sql::guard::TempDir::new("stop-adopt-fail");
        let root = directory.path();
        std::fs::create_dir_all(root.join("data")).expect("data root");
        std::fs::create_dir_all(root.join("projects")).expect("projects root");
        let database = Arc::new(Mutex::new(
            Database::open(
                &root.join("app.db"),
                OpenOptions::default(),
                crate::clock::unix_now(),
            )
            .expect("a database opens"),
        ));
        let session = database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: None,
                    base_commit: None,
                },
                crate::clock::unix_now(),
            )
            .expect("a session is creatable");
        let fake = FakeBroker::new();
        fake.respond(
            Operation::StopSession {
                session_id: session.id.clone(),
            },
            Outcome::Stopped { stopped: true },
        );
        fake.respond(
            Operation::AdoptWorktree {
                session_id: session.id.clone(),
                project: session.project.clone(),
                owner_uid: holosmith_core::container::owner_of(&root.join("data"))
                    .expect("data owner")
                    .0,
                owner_gid: holosmith_core::container::owner_of(&root.join("data"))
                    .expect("data owner")
                    .1,
            },
            Outcome::Refused {
                code: "worktree_not_allowed".to_string(),
                sentence: "the helper refused".to_string(),
                fetch: None,
            },
        );
        let backend = BrokerBackend::for_test(
            ContainerSettings::at(root.join("projects"), root.join("data")),
            Arc::new(fake),
        );
        let stopper = Stopper::new(Backends::broker(backend), database);
        stopper.stop(&session).await.expect("stop still succeeds");
    }
}
