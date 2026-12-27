//! Session request validation.

use holosmith_core::broker_protocol::SessionRequest;
use holosmith_core::container::{Mounts, WorktreePaths};
use holosmith_core::device::{DeviceCatalog, DeviceFilesystem, HostDeviceFilesystem};

use crate::settings::Settings;

use super::Refusal;
use super::devices::ResolvedDevice;
use super::mounts;
use super::networks;
use super::runtimes::{RuntimeAvailability, RuntimeRef, resolve_available};

/// A session request that passed every pure policy check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedSession {
    pub runtime: RuntimeRef,
    pub devices: Vec<ResolvedDevice>,
}

/// Validate a session request without a daemon probe (the host filesystem answers device presence).
pub fn validate(
    settings: &Settings,
    request: &SessionRequest,
    catalog: &DeviceCatalog,
) -> Result<ValidatedSession, Refusal> {
    validate_inner(settings, request, None, &HostDeviceFilesystem, catalog)
}

/// Validate a session request, including the daemon's runtime list and the device filesystem adapter.
pub fn validate_with(
    settings: &Settings,
    request: &SessionRequest,
    runtimes: &dyn RuntimeAvailability,
    devices: &dyn DeviceFilesystem,
    catalog: &DeviceCatalog,
) -> Result<ValidatedSession, Refusal> {
    validate_inner(settings, request, Some(runtimes), devices, catalog)
}

fn validate_inner(
    settings: &Settings,
    request: &SessionRequest,
    runtimes: Option<&dyn RuntimeAvailability>,
    device_filesystem: &dyn DeviceFilesystem,
    catalog: &DeviceCatalog,
) -> Result<ValidatedSession, Refusal> {
    networks::validate_session_id(&request.session_id)?;
    networks::session_network_name(&request.session_id)?;
    if !holosmith_core::project::name_is_valid(&request.project) {
        return Err(Refusal::new(
            "invalid_project",
            format!("`{}` is not a safe project name", request.project),
        ));
    }
    if request.model.trim().is_empty() || request.model.contains('\0') {
        return Err(Refusal::new(
            "invalid_model",
            "the session request names no model",
        ));
    }
    if request.thinking.trim().is_empty() || request.thinking.contains('\0') {
        return Err(Refusal::new(
            "invalid_thinking",
            "the session request names no thinking level",
        ));
    }
    let helper = request.helper.as_path();
    if helper != settings.helper || !helper.is_file() {
        return Err(Refusal::new(
            "invalid_helper",
            format!(
                "{} is not this machine's session helper {}",
                helper.display(),
                settings.helper.display()
            ),
        ));
    }
    let runtime = match runtimes {
        None => settings.runtimes.resolve(request.runtime.as_deref())?,
        Some(probe) => resolve_available(&settings.runtimes, request.runtime.as_deref(), probe)?,
    };
    let parsed_devices: Vec<holosmith_core::device::DeviceName> = request
        .devices
        .iter()
        .map(|name| {
            holosmith_core::device::DeviceName::parse(name)
                .map_err(|error| Refusal::new("invalid_device", error))
        })
        .collect::<Result<_, _>>()?;
    if let Some(problem) = holosmith_core::device::duplicate_device_problem(&parsed_devices) {
        return Err(Refusal::new("invalid_device", problem));
    }
    let devices = catalog.resolve_all_in(&request.devices, &request.project, device_filesystem)?;

    let (worktree_path, repository) =
        worktree_path(settings, &request.project, &request.session_id);
    let worktree = WorktreePaths::new(&worktree_path, &repository);
    let home = settings
        .config
        .data_root
        .join("sessions")
        .join(&request.session_id)
        .join("pi-home");
    let standard = Mounts::of(&worktree, home.clone(), helper);
    mounts::validate_session(
        settings,
        helper,
        &standard,
        &request.mounts,
        &home,
        &request.resources,
    )?;
    Ok(ValidatedSession { runtime, devices })
}

/// Owned worktree path and repository for one session.
pub fn worktree_path(
    settings: &Settings,
    project: &str,
    session_id: &str,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let repository = settings.config.projects_root.join(project);
    let worktree = settings
        .config
        .projects_root
        .join(holosmith_core::project::WORKTREES_DIR)
        .join(session_id);
    (worktree, repository)
}
