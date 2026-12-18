//! A session worktree's path shape for broker-owned ownership adoption.
//!
//! The broker is handed a session id and project, never a host path. It derives `<projects_root>/.worktrees/<id>`
//! from the naming rule and validates every existing component is a real directory inside the projects root, so a
//! symlink planted under the root cannot make the trusted chown helper mount a foreign tree. The helper itself is
//! composed only by [`crate::worktree_owner`] from this validated path: one bind mount at `/work` and one fixed
//! `chown` action.

use std::path::{Path, PathBuf};

use holosmith_core::project::WORKTREES_DIR;

use crate::settings::Settings;

use super::Refusal;
use super::mounts_whitelist::clean_absolute;
use super::networks::validate_session_id;

/// One session's validated worktree path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeStorage {
    /// `<projects_root>/.worktrees/<id>`: the only host tree an ownership helper may mount.
    pub worktree: PathBuf,
}

impl WorktreeStorage {
    /// Validate the project and session id and the path chain from the projects root down to the worktree.
    ///
    /// A worktree that does not exist yet is a valid path for a no-op: a delete retry or a stop of a session whose
    /// worktree was already removed has nothing to adopt. Every component that does exist must be a directory, not
    /// a symlink, and must resolve inside the projects root.
    pub fn of(settings: &Settings, project: &str, session_id: &str) -> Result<Self, Refusal> {
        if !holosmith_core::project::name_is_valid(project) {
            return Err(Refusal::new(
                "invalid_project",
                format!("`{project}` is not a safe project name"),
            ));
        }
        validate_session_id(session_id)?;
        let projects_root = &settings.config.projects_root;
        if !clean_absolute(projects_root) {
            return Err(Refusal::new(
                "worktree_not_allowed",
                format!(
                    "the projects root {} is not a clean absolute path, so a worktree cannot be named under it",
                    projects_root.display()
                ),
            ));
        }
        let worktree = projects_root.join(WORKTREES_DIR).join(session_id);
        validate_chain(projects_root, &worktree)?;
        Ok(Self { worktree })
    }
}

fn validate_chain(projects_root: &Path, worktree: &Path) -> Result<(), Refusal> {
    let real_root = std::fs::canonicalize(projects_root).ok();
    for path in [projects_root.join(WORKTREES_DIR), worktree.to_path_buf()] {
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(Refusal::new(
                    "worktree_not_allowed",
                    format!(
                        "the session worktree path {} could not be read ({error})",
                        path.display()
                    ),
                ));
            }
        };
        if metadata.file_type().is_symlink() {
            return Err(Refusal::new(
                "worktree_not_allowed",
                format!(
                    "the session worktree path {} is a symlink, and an ownership helper mounts only the session's own worktree",
                    path.display()
                ),
            ));
        }
        if !metadata.is_dir() {
            return Err(Refusal::new(
                "worktree_not_allowed",
                format!(
                    "the session worktree path {} is not a directory",
                    path.display()
                ),
            ));
        }
        if let Some(root) = &real_root {
            let real = std::fs::canonicalize(&path).map_err(|error| {
                Refusal::new(
                    "worktree_not_allowed",
                    format!(
                        "the session worktree path {} could not be resolved ({error})",
                        path.display()
                    ),
                )
            })?;
            if !real.starts_with(root) {
                return Err(Refusal::new(
                    "worktree_not_allowed",
                    format!(
                        "the session worktree path {} resolves outside the projects root {}",
                        path.display(),
                        projects_root.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}
