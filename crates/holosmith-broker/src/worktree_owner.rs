//! Broker-owned worktree ownership adoption after a Sysbox session.
//!
//! A Sysbox session's root-in-userns passthrough can create host-root-owned files inside the session's bind-mounted
//! worktree. The controller runs as an unprivileged host account and cannot `chown` them, so the broker — the one
//! role holding the Docker socket — runs a trusted minimal helper container: a fixed `chown` to the host worktree
//! owner, mounting only the session's own worktree at `/work`, network-free, with only the capabilities needed to
//! change ownership. There is no general privileged helper and no caller-supplied mount or command.
//!
//! [`WorktreeOwnership`] is the port at this seam. [`DockerWorktreeOwnership`] is its real adapter over
//! [`Docker::run_ephemeral`]; tests may substitute a fake implementing the trait. The pure rule — which entries
//! in the tree carry an owner other than the target — lives in `holosmith_core::container`.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use holosmith_core::container::{WORKDIR, WorktreeOwner, ownership_mismatches};

use crate::docker::{Docker, DockerError};

/// How long the ownership helper may take: a `chown -R` over a session's worktree, bounded like storage cleanup.
pub const OWNERSHIP_TIMEOUT: Duration = Duration::from_secs(30);

/// Why an ownership adoption did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnershipError {
    /// The worktree path is not a directory, or is a symlink the helper must not mount.
    NotADirectory { path: PathBuf },
    /// The host Docker adapter failed to run the trusted helper.
    Docker(DockerError),
}

impl fmt::Display for OwnershipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotADirectory { path } => write!(
                f,
                "{} is not a session worktree directory, so it was not mounted into the ownership helper",
                path.display()
            ),
            Self::Docker(error) => write!(f, "the ownership helper failed: {error}"),
        }
    }
}

impl std::error::Error for OwnershipError {}

impl From<DockerError> for OwnershipError {
    fn from(error: DockerError) -> Self {
        Self::Docker(error)
    }
}

/// The run arguments for the trusted ownership helper: one mount at `/work`, one fixed recursive `chown`.
///
/// The helper runs as root with all capabilities dropped and only `CHOWN` and `DAC_OVERRIDE` added, so it can
/// change ownership of entries a root-in-userns session created and traverse a host-owned directory whose mode
/// denies others. It carries `--rm`, no network, `no-new-privileges`, and the base image every project recipe
/// extends. Nothing from a request reaches this argv except the validated worktree path and two integer ids.
pub fn ownership_run_args(
    image: &str,
    worktree: &Path,
    owner_uid: u32,
    owner_gid: u32,
) -> Vec<String> {
    let owner = WorktreeOwner::new(owner_uid, owner_gid);
    vec![
        "run".to_string(),
        "--rm".to_string(),
        "--network".to_string(),
        "none".to_string(),
        "--user".to_string(),
        "0:0".to_string(),
        "--cap-drop".to_string(),
        "ALL".to_string(),
        "--cap-add".to_string(),
        "CHOWN".to_string(),
        "--cap-add".to_string(),
        "DAC_OVERRIDE".to_string(),
        "--security-opt".to_string(),
        "no-new-privileges".to_string(),
        "--entrypoint".to_string(),
        "chown".to_string(),
        "-v".to_string(),
        format!("{}:{WORKDIR}", worktree.display()),
        image.to_string(),
        "-R".to_string(),
        "-h".to_string(),
        owner.spec(),
        WORKDIR.to_string(),
    ]
}

/// The ownership-adoption port at the broker seam.
pub trait WorktreeOwnership: Send + Sync {
    /// Adopt every entry in `worktree` that is not owned by `(owner_uid, owner_gid)`, returning the paths that
    /// needed adoption. Idempotent: an already-owned tree starts no helper and answers an empty list.
    fn adopt(
        &self,
        worktree: &Path,
        owner_uid: u32,
        owner_gid: u32,
    ) -> Result<Vec<PathBuf>, OwnershipError>;

    /// Ensure the tree is owned by `(owner_uid, owner_gid)`; the idempotent form callers use.
    fn ensure_owned(
        &self,
        worktree: &Path,
        owner_uid: u32,
        owner_gid: u32,
    ) -> Result<Vec<PathBuf>, OwnershipError> {
        self.adopt(worktree, owner_uid, owner_gid)
    }
}

/// The real broker adapter: checks the tree, composes the fixed helper argv and runs it ephemerally over Docker.
#[derive(Clone)]
pub struct DockerWorktreeOwnership<'a> {
    docker: &'a dyn Docker,
    image: String,
}

impl<'a> DockerWorktreeOwnership<'a> {
    pub fn new(docker: &'a dyn Docker, image: impl Into<String>) -> Self {
        Self {
            docker,
            image: image.into(),
        }
    }
}

impl DockerWorktreeOwnership<'_> {
    /// The mismatches a scan finds, or empty when the tree is absent or already owned.
    fn changed_paths(
        &self,
        worktree: &Path,
        owner: WorktreeOwner,
    ) -> Result<Vec<PathBuf>, OwnershipError> {
        let metadata = match std::fs::symlink_metadata(worktree) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_error) => {
                return Err(OwnershipError::NotADirectory {
                    path: worktree.to_path_buf(),
                });
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(OwnershipError::NotADirectory {
                path: worktree.to_path_buf(),
            });
        }
        match ownership_mismatches(worktree, owner) {
            Ok(paths) => Ok(paths),
            // An unreadable directory is not proof the tree is already owned; the helper may repair the modes and
            // ownership the walk could not enter. Report the root as the entry to adopt.
            Err(_) => Ok(vec![worktree.to_path_buf()]),
        }
    }
}

impl WorktreeOwnership for DockerWorktreeOwnership<'_> {
    fn adopt(
        &self,
        worktree: &Path,
        owner_uid: u32,
        owner_gid: u32,
    ) -> Result<Vec<PathBuf>, OwnershipError> {
        let owner = WorktreeOwner::new(owner_uid, owner_gid);
        let changed = self.changed_paths(worktree, owner)?;
        if changed.is_empty() || !worktree.exists() {
            return Ok(Vec::new());
        }
        let arguments = ownership_run_args(&self.image, worktree, owner_uid, owner_gid);
        let _ = self
            .docker
            .run_ephemeral(&arguments, OWNERSHIP_TIMEOUT)
            .map_err(OwnershipError::Docker)?;
        Ok(changed)
    }
}
