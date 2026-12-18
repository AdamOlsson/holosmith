//! The delete flow's ownership hook.
//!
//! A delete is never refused, and a worktree holding host-root-owned files is the shape a Sysbox session can
//! leave behind. Before host git removes the worktree (or before the controller removes any other tree), the
//! broker's trusted helper returns the session's worktree to the host owner. The hook is best effort: a broker
//! that is away is a warning, because a delete still removes what it can and the row still goes.

use crate::state::sessions::Session;

/// Ask the broker to adopt the worktree owner before the delete removes the worktree, logging a refusal.
///
/// Called from [`crate::backend::BrokerBackend::delete`] after the container is gone and before host git runs its
/// worktree removal, so a root-owned directory in the tree cannot make `git worktree remove --force` fail.
pub async fn adopt_before_worktree_removal(
    backend: &crate::backend::BrokerBackend,
    session: &Session,
) {
    if let Err(error) = backend.adopt_worktree(session).await {
        tracing::warn!(
            target: "holosmith::delete",
            session = %session.id,
            %error,
            "the session's worktree ownership could not be adopted before the delete removed it"
        );
    }
}
