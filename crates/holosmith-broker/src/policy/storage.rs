//! A session's host storage: the directory its files live in and the inner Docker daemon's data.
//!
//! The path rule lives here once so create, delete, reconcile and the storage lifecycle work that builds on this
//! seam agree about where a session's Docker data is. The inner daemon may write host-root-owned files into
//! `<data>/sessions/<id>/docker`; its cleanup and measurement are broker-owned operations rather than the
//! controller's host-user `remove_dir_all` and `du`.

use std::path::{Path, PathBuf};

use holosmith_core::container::{SESSIONS, session_dir, session_docker_dir};

use crate::settings::Settings;

use super::Refusal;
use super::mounts_whitelist::clean_absolute;
use super::networks::validate_session_id;

/// One session's two host storage paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionStorage {
    /// `<data>/sessions/<id>`: pi-home, the session log and the Docker data directory.
    pub session_dir: PathBuf,
    /// `<data>/sessions/<id>/docker`: the bind source mounted at `/var/lib/docker` for a Sysbox session.
    pub docker_dir: PathBuf,
}

impl SessionStorage {
    /// Validate the session id and the path chain, then answer the two paths.
    ///
    /// Every existing component from `<data>/sessions` down to the Docker directory must be a real directory, not a
    /// symlink, and must resolve inside the data root. The controller creates session directories itself, so a
    /// link there is not a session's own shape and could make a delete mount or remove another tree.
    pub fn of(settings: &Settings, session_id: &str) -> Result<Self, Refusal> {
        validate_session_id(session_id)?;
        let data_root = &settings.config.data_root;
        if !clean_absolute(data_root) {
            return Err(Refusal::new(
                "storage_not_allowed",
                format!(
                    "the data root {} is not a clean absolute path, so a session's storage cannot be named under it",
                    data_root.display()
                ),
            ));
        }
        let session_dir = session_dir(data_root, session_id);
        let docker_dir = session_docker_dir(data_root, session_id);
        validate_chain(data_root, &session_dir, &docker_dir)?;
        Ok(Self {
            session_dir,
            docker_dir,
        })
    }

    /// Create the Docker data directory before a Sysbox session's container binds it.
    pub fn ensure_docker_dir(&self) -> Result<(), Refusal> {
        std::fs::create_dir_all(&self.docker_dir).map_err(|error| {
            Refusal::new(
                "docker_failed",
                format!(
                    "the session's Docker storage {} could not be created ({error})",
                    self.docker_dir.display()
                ),
            )
        })
    }
}

fn validate_chain(data_root: &Path, session: &Path, docker: &Path) -> Result<(), Refusal> {
    let real_root = std::fs::canonicalize(data_root).ok();
    for path in [
        data_root.join(SESSIONS),
        session.to_path_buf(),
        docker.to_path_buf(),
    ] {
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(Refusal::new(
                    "storage_not_allowed",
                    format!(
                        "the session storage path {} could not be read ({error})",
                        path.display()
                    ),
                ));
            }
        };
        if metadata.file_type().is_symlink() {
            return Err(Refusal::new(
                "storage_not_allowed",
                format!(
                    "the session storage path {} is a symlink, and a session's storage must be under {}",
                    path.display(),
                    data_root.display()
                ),
            ));
        }
        if !metadata.is_dir() {
            return Err(Refusal::new(
                "storage_not_allowed",
                format!(
                    "the session storage path {} is not a directory",
                    path.display()
                ),
            ));
        }
        if let Some(root) = &real_root {
            let real = std::fs::canonicalize(&path).map_err(|error| {
                Refusal::new(
                    "storage_not_allowed",
                    format!(
                        "the session storage path {} could not be resolved ({error})",
                        path.display()
                    ),
                )
            })?;
            if !real.starts_with(root) {
                return Err(Refusal::new(
                    "storage_not_allowed",
                    format!(
                        "the session storage path {} resolves outside the data root {}",
                        path.display(),
                        data_root.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}
