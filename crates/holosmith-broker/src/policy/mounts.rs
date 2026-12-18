//! Mount validation for each container kind.

use std::path::Path;

use holosmith_core::broker_protocol::{MountSource, MountSpec};
use holosmith_core::container::{Mount, Mounts, Source};

use crate::settings::Settings;

use super::Refusal;
use super::mounts_whitelist::{validate_destination, validate_session_source};

fn source_of(source: MountSource) -> Source {
    match source {
        MountSource::Directory => Source::Directory,
        MountSource::File => Source::File,
    }
}

fn to_mount(spec: &MountSpec) -> Mount {
    Mount {
        host: spec.host.clone(),
        at: spec.at.clone(),
        read_only: spec.read_only,
        source: source_of(spec.source),
    }
}

fn check_exists(mount: &Mount) -> Result<(), Refusal> {
    if !mount.host.exists() {
        return Err(Refusal::new(
            "mount_missing",
            format!(
                "the mount source {} is not there: a missing bind source would become an empty directory",
                mount.host.display()
            ),
        ));
    }
    let right_kind = match mount.source {
        Source::Directory => mount.host.is_dir(),
        Source::File => mount.host.is_file(),
    };
    if !right_kind {
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "the mount source {} is not the {} the mount requires",
                mount.host.display(),
                match mount.source {
                    Source::Directory => "directory",
                    Source::File => "file",
                }
            ),
        ));
    }
    Ok(())
}

fn validate_explicit(
    settings: &Settings,
    kinds: &[MountSpec],
    helper: Option<&Path>,
) -> Result<(), Refusal> {
    for spec in kinds {
        validate_destination(&spec.at)?;
        validate_session_source(settings, &spec.host, helper)?;
        check_exists(&to_mount(spec))?;
    }
    Ok(())
}

/// Validate a session's derived six mounts and its explicit extra mounts.
pub fn validate_session(
    settings: &Settings,
    helper: &Path,
    standard: &Mounts,
    explicit: &[MountSpec],
) -> Result<(), Refusal> {
    for mount in standard.all() {
        validate_destination(&mount.at)?;
        validate_session_source(settings, &mount.host, Some(helper))?;
    }
    if let Err(unmountable) = standard.check() {
        return Err(Refusal::new("mount_missing", unmountable.to_string()));
    }
    validate_explicit(settings, explicit, Some(helper))
}

/// Validate a companion's explicit mounts. A companion has no standard session mounts of its own yet.
pub fn validate_companion(settings: &Settings, explicit: &[MountSpec]) -> Result<(), Refusal> {
    validate_explicit(settings, explicit, None)
}
