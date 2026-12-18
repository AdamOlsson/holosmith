//! The delete flow's background half: what happens after the row is `deleting`.
//!
//! `DELETE /api/sessions/{id}` does everything a client must be able to *see* the result of — applying the
//! transition — and then hands the session to this task and answers 202. Removing what the backend owns, the key
//! and the row is off the request's task for the same reason provisioning is: a `docker rm` must never be
//! something a tap waits for.
//!
//! Five steps, in this order, and each one is a decision:
//!
//! 1. **Revoke the session's dummy key.** First, because a key that spends money should stop
//!    working the moment the operator asked [(`revoke_key`)](revoke_key).
//! 2. **Archive the session's record** ([`crate::archive`]): `session.log` and pi's transcript, under
//!    `<data>/archive/<project>/`. Before the removal, because the removal takes the files it copies. Its failure
//!    is one `warn` and nothing else — the corpus can have holes, and a delete is never blocked by its own
//!    archive. This is a record for later analysis and never a backup: nothing in it can restore a worktree.
//! 3. **Remove what the backend owns** — [`SessionBackend::delete`], which is the container, its network, the
//!    worktree, the branch, the WIP ref and the session directory in one call. A backend that *cannot* delete
//!    has created nothing to remove, so the flow carries on; any other failure means resources may still be
//!    there, so the row stays `deleting` and a repeat request retries this task.
//! 4. **Remove the row and its event log**, in one transaction: the row is what names the
//!    resources, so nothing before it may claim the session is gone.
//! 5. **Close the session's streams.** Last, so that a backend whose teardown outlives the writer's
//!    25 ms tick still lets a client already watching see `deleting` before the stream ends; a client
//!    that reconnects afterwards opens a stream for a row that is gone and is answered `not_found`.
//!    (With the stub, and with the broker-backed backend, the removal finishes inside that tick, so the
//!    frame is usually dropped by the writer rather than delivered — the ordering is for the backend
//!    that takes real time, not for these.)
//!
//! This is not a state machine: the row is `deleting` before this task exists, and the table has no
//! way out of `deleting` — the only exit is the removal, which is step 4.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::task::JoinHandle;

use crate::archive;
use crate::backend::{BackendError, Backends, SessionBackend};
use crate::state::db::Database;
use crate::state::events::StreamRegistry;
use crate::state::sessions::Session;

/// The reason the ladder records when a delete had to force-stop a running turn.
///
/// It reaches the row's `status_reason` for the moment between rung 2 and the removal — long enough
/// for the `session.status` event that reports it, which is why it is a word rather than nothing.
pub const DELETED: &str = "deleted";

/// The delete flow's handles: what removes the resources, where the row is, and who to close.
///
/// `Clone` for the same reason [`crate::session_host::provisioner::Provisioner`] is: the handler builds one per
/// accepted delete and hands it to a task, and the three fields are a backend value, one `Arc` and
/// a cheap registry handle.
#[derive(Debug, Clone)]
pub struct Deleter {
    backend: Backends,
    database: Arc<Mutex<Database>>,
    streams: StreamRegistry,
    /// `<data>/secrets/keys.toml`: the session's dummy key is removed here before the backend tears anything
    /// down. A key that spends money must stop working the moment the operator asked.
    secrets: PathBuf,
    /// The machine's data root: `<data>/sessions/<id>` is what the record is copied out of, and
    /// `<data>/archive/<project>/` is where it is copied to.
    data_root: PathBuf,
}

impl Deleter {
    pub fn new(
        backend: Backends,
        database: Arc<Mutex<Database>>,
        streams: StreamRegistry,
        secrets: PathBuf,
        data_root: PathBuf,
    ) -> Self {
        Self {
            backend,
            database,
            streams,
            secrets,
            data_root,
        }
    }

    /// Hand `session` to a background task and return immediately.
    pub fn spawn(self, session: Session) -> JoinHandle<()> {
        tokio::spawn(async move { self.remove(&session).await })
    }

    /// Remove `session`, which the caller has already moved to `deleting`.
    ///
    /// Public for the reason the other runners' `run` is: a test can await the removal instead of
    /// racing a spawned task.
    ///
    /// Every ending closes the streams, because a session in `deleting` is nobody's to watch any
    /// more. A failure leaves the row as it is, with the message in the log and the operator's next
    /// `DELETE` as the retry.
    pub async fn remove(&self, session: &Session) {
        revoke_key(session, &self.secrets);
        self.archive(session).await;
        // No expected-stop flag here, deliberately: the *backend* is what makes a delete's exit quiet, by
        // forgetting the launch before it removes the container (ADR-0039). The flag would say
        // "the server asked for this stop", which the row is about to stop existing for.
        match self.backend.delete(session).await {
            Ok(()) => {}
            // A backend that cannot delete has never built anything for this session: it refuses
            // provisioning too (the one thing `BackendError::Unsupported` is for, ADR-0015). So the
            // removal is what the client was promised, and the row goes.
            Err(error @ BackendError::Unsupported { .. }) => tracing::warn!(
                target: "holosmith::deleter",
                session = %session.id,
                %error,
                "the backend cannot remove a session, and has nothing to remove"
            ),
            // A failure here means the resources may still exist: removing the row would hide them,
            // and the operator can retry the delete, which runs this task again.
            Err(error) => {
                tracing::error!(
                    target: "holosmith::deleter",
                    session = %session.id,
                    %error,
                    "the backend did not remove the session; it is left deleting"
                );
                self.close(&session.id);
                return;
            }
        }
        match self.remove_row(&session.id) {
            Ok(true) => tracing::info!(
                target: "holosmith::deleter",
                session = %session.id,
                "session removed"
            ),
            Ok(false) => tracing::warn!(
                target: "holosmith::deleter",
                session = %session.id,
                "the session was already gone"
            ),
            Err(error) => tracing::error!(
                target: "holosmith::deleter",
                session = %session.id,
                %error,
                "the session's row could not be removed; it is left deleting"
            ),
        }
        self.close(&session.id);
    }

    /// Copy the session's record into the archive, and say in the log if it could not be done.
    ///
    /// Off the worker because the transcript is a few megabytes of file copying, and the failure is a `warn` for
    /// the reason [`crate::archive`] gives: the corpus can have holes and a delete is never blocked by its own
    /// archive.
    async fn archive(&self, session: &Session) {
        let root = self.data_root.clone();
        let archived = session.clone();
        let now = crate::clock::unix_now();
        let written =
            tokio::task::spawn_blocking(move || archive::write(&root, &archived, now)).await;
        match written {
            Ok(Ok(directory)) => tracing::info!(
                target: "holosmith::deleter",
                session = %session.id,
                record = %directory.display(),
                "the session's record was archived"
            ),
            Ok(Err(error)) => tracing::warn!(
                target: "holosmith::deleter",
                session = %session.id,
                %error,
                "the session's record could not be archived; the delete goes ahead"
            ),
            Err(error) => tracing::warn!(
                target: "holosmith::deleter",
                session = %session.id,
                %error,
                "archiving the session's record did not finish; the delete goes ahead"
            ),
        }
    }

    /// The one transaction: the log and then the row, through the repository that owns each.
    fn remove_row(&self, session_id: &str) -> Result<bool, crate::state::sessions::RepoError> {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        database.sessions().remove(session_id)
    }

    /// End every stream open on the session, which is the last thing the client sees of it.
    fn close(&self, session_id: &str) {
        let closed = self.streams.close(session_id);
        tracing::debug!(
            target: "holosmith::deleter",
            session = session_id,
            closed,
            "closed the session's streams"
        );
    }
}

/// Revoke the dummy API key this session spends with (spec item 9, item 14's risk table: "key
/// revoked on delete").
///
/// **A named no-op, deliberately.** No session has a key yet: issues one per session and
/// wires the revocation here. The call site is the story's, because "revoked on delete" is a promise
/// that has to have somewhere to land — a later story that found no hook would have to invent the
/// ordering as well as the mechanism.
fn revoke_key(session: &Session, secrets: &std::path::Path) {
    let store = crate::key::Store::new(secrets);
    match store.revoke(&session.id) {
        Ok(true) => tracing::info!(
            target: "holosmith::deleter",
            session = %session.id,
            "the session's dummy key was revoked"
        ),
        Ok(false) => tracing::debug!(
            target: "holosmith::deleter",
            session = %session.id,
            "the session had no dummy key to revoke"
        ),
        Err(error) => tracing::warn!(
            target: "holosmith::deleter",
            session = %session.id,
            %error,
            "the session's dummy key could not be revoked; the key file is the operator's to repair"
        ),
    }
}
