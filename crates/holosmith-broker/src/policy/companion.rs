//! Companion declaration validation.

use holosmith_core::broker_protocol::CompanionRequest;
use holosmith_core::companion::Companion;
use holosmith_core::device::{DeviceCatalog, DeviceFilesystem, HostDeviceFilesystem};

use crate::settings::Settings;

use super::Refusal;
use super::devices::ResolvedDevice;
use super::mounts;
use super::runtimes::{RuntimeAvailability, RuntimeRef, resolve_available};

/// A companion request that passed validation and compiled into the core declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCompanion {
    pub companion: Companion,
    pub runtime: RuntimeRef,
    pub devices: Vec<ResolvedDevice>,
}

/// Validate a companion declaration without a daemon probe (the host filesystem answers device presence).
pub fn validate(
    settings: &Settings,
    project: &str,
    request: &CompanionRequest,
    catalog: &DeviceCatalog,
) -> Result<ValidatedCompanion, Refusal> {
    validate_inner(
        settings,
        project,
        request,
        None,
        &HostDeviceFilesystem,
        catalog,
    )
}

/// Validate a companion against the daemon's runtime list and the device filesystem adapter.
pub fn validate_with(
    settings: &Settings,
    project: &str,
    request: &CompanionRequest,
    runtimes: &dyn RuntimeAvailability,
    devices: &dyn DeviceFilesystem,
    catalog: &DeviceCatalog,
) -> Result<ValidatedCompanion, Refusal> {
    validate_inner(settings, project, request, Some(runtimes), devices, catalog)
}

fn validate_inner(
    settings: &Settings,
    project: &str,
    request: &CompanionRequest,
    runtimes: Option<&dyn RuntimeAvailability>,
    device_filesystem: &dyn DeviceFilesystem,
    catalog: &DeviceCatalog,
) -> Result<ValidatedCompanion, Refusal> {
    if !holosmith_core::project::name_is_valid(project) {
        return Err(Refusal::new(
            "invalid_project",
            format!("`{project}` is not a safe project name"),
        ));
    }
    let runtime_name = match &request.runtime {
        None => None,
        Some(text) => Some(
            holosmith_core::runtime::RuntimeName::parse(text)
                .map_err(|error| Refusal::new("invalid_runtime", error))?,
        ),
    };
    let mut devices = Vec::with_capacity(request.devices.len());
    for name in &request.devices {
        devices.push(
            holosmith_core::device::DeviceName::parse(name)
                .map_err(|error| Refusal::new("invalid_device", error))?,
        );
    }
    if let Some(problem) = holosmith_core::device::duplicate_device_problem(&devices) {
        return Err(Refusal::new("invalid_device", problem));
    }
    let companion = Companion {
        name: request.name.clone(),
        dockerfile: request.dockerfile.clone(),
        runtime: runtime_name,
        devices,
    };
    companion
        .validate()
        .map_err(|problem| Refusal::new("invalid_companion", format!("companion: {problem}")))?;
    let runtime = match runtimes {
        None => settings.runtimes.resolve(request.runtime.as_deref())?,
        Some(probe) => resolve_available(&settings.runtimes, request.runtime.as_deref(), probe)?,
    };
    let resolved_devices = catalog.resolve_all_in(&request.devices, project, device_filesystem)?;
    mounts::validate_companion(settings, &request.mounts)?;
    Ok(ValidatedCompanion {
        companion,
        runtime,
        devices: resolved_devices,
    })
}
