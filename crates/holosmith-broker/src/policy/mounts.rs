//! Mount validation for each container kind.

use std::path::Path;

use holosmith_core::broker_protocol::{MountSource, MountSpec};
use holosmith_core::container::{Mount, Mounts, ResourceSource, Source, resource_at};

use crate::settings::Settings;

use super::Refusal;
use super::mounts_whitelist::{
    validate_destination, validate_resource_source, validate_session_source,
};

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

/// Validate a session's derived six mounts, its explicit extra mounts and its configured host Pi resources.
pub fn validate_session(
    settings: &Settings,
    helper: &Path,
    standard: &Mounts,
    explicit: &[MountSpec],
    home: &Path,
    resources: &[ResourceSource],
) -> Result<(), Refusal> {
    for mount in standard.all() {
        validate_destination(&mount.at)?;
        validate_session_source(settings, &mount.host, Some(helper))?;
    }
    if let Err(unmountable) = standard.check() {
        return Err(Refusal::new("mount_missing", unmountable.to_string()));
    }
    validate_explicit(settings, explicit, Some(helper))?;
    validate_resources(settings, home, resources)
}

/// Validate configured host Pi resource sources and their mount destinations under `home`.
///
/// A source that does not exist on the host is not refused here because the broker may not see it; the container
/// is composed with `--mount`, which fails the create rather than creating an empty directory (ADR-0215).
pub fn validate_resources(
    settings: &Settings,
    home: &Path,
    resources: &[ResourceSource],
) -> Result<(), Refusal> {
    for source in resources {
        validate_resource_source(settings, source)?;
        validate_destination(&resource_at(home, source.kind, source.index))?;
    }
    Ok(())
}

/// Validate a companion's explicit mounts. A companion has no standard session mounts of its own yet.
pub fn validate_companion(settings: &Settings, explicit: &[MountSpec]) -> Result<(), Refusal> {
    validate_explicit(settings, explicit, None)
}
