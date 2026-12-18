//! The merge flow's ownership hook.
//!
//! A merge is host git work over the session's worktree, and a Sysbox session may have left host-root-owned
//! entries there. Adopting the worktree to the host owner before the merge's dirty-work read and temporary
//! worktree lets git traverse and copy the files, and leaves the session's worktree host-owned after the merge.
//! The hook is best effort: a broker that is away must not turn a host-git merge into a different refusal.

use crate::backend::{Backends, SessionBackend};
use crate::state::sessions::Session;

/// Ask the broker to adopt the session worktree's owner for a merge, logging a refusal.
pub async fn adopt_for_merge(backend: &Backends, session: &Session) {
    if let Err(error) = backend.adopt_worktree(session).await {
        tracing::warn!(
            target: "holosmith::merge",
            session = %session.id,
            %error,
            "the session's worktree ownership could not be adopted before the merge"
        );
    }
}
