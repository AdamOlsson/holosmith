//! The CLI's wrapper over the shared image-build engine: it supplies this process's own artifact.

use std::path::Path;

pub use holosmith_broker::images::BuildError;
pub use holosmith_broker::images::imagebuild::{
    Artifact, Currency, DIRECTORY, LABEL, LOCKS, Lock, image_lock, log_path, machine_lock,
};

use crate::progress::Progress;
use crate::version::VersionInfo;
use holosmith_broker::containers::ContainerSettings;
use holosmith_broker::docker::cli::Docker;
use holosmith_broker::images;

fn current_artifact() -> Result<Artifact, BuildError> {
    let binary = std::env::current_exe().map_err(|error| {
        BuildError::new(
            "build_failed",
            format!(
                "this process's own path could not be read ({error}), and the build's context is an archive \
                 holding the Dockerfile and this program"
            ),
        )
    })?;
    let digest =
        images::own_digest().map_err(|sentence| BuildError::new("build_failed", sentence))?;
    let release = VersionInfo::current();
    Ok(Artifact::from_release(binary, digest, &release))
}

pub fn ensure(
    docker: &Docker,
    settings: &ContainerSettings,
    project: &str,
    project_root: &Path,
    currency: Currency,
    progress: &mut dyn Progress,
) -> Result<String, BuildError> {
    let artifact = current_artifact()?;
    holosmith_broker::images::imagebuild::ensure(
        docker,
        settings,
        project,
        project_root,
        currency,
        progress,
        &artifact,
    )
}

pub fn ensure_base(
    docker: &Docker,
    settings: &ContainerSettings,
    currency: Currency,
    progress: &mut dyn Progress,
) -> Result<String, BuildError> {
    let artifact = current_artifact()?;
    holosmith_broker::images::imagebuild::ensure_base(
        docker, settings, currency, progress, &artifact,
    )
}
