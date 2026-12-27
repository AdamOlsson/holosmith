//! Doctor's device-catalogue check: each project's `[devices]` bindings and the devices its declarations request.

use std::path::Path;

use holosmith_core::device::{DeviceCatalog, DeviceFilesystem};

use super::{Check, Depth, Finding, Machine, catalogue_problem, project_entries};
use crate::config::Config;

struct MachineDevices<'a>(&'a dyn Machine);

impl DeviceFilesystem for MachineDevices<'_> {
    fn present(&self, path: &Path) -> bool {
        self.0.device_present(path)
    }
}

/// Findings for configured device mappings and project device declarations.
///
/// A machine with no project device table and no project naming a device produces no line. Each configured binding
/// gets one line naming whether its host path is present; each project request that is unknown, restricted, or absent
/// gets a clear line naming the project and the logical device — information in `--quick` and a failure in `--full`
/// (ADR-0193 D4, as moved to the project file by ADR-0216).
pub fn findings(config: &Config, machine: &dyn Machine, depth: Depth) -> Vec<Finding> {
    let filesystem = MachineDevices(machine);
    let mut findings = Vec::new();

    for (project, root) in project_entries(config) {
        let Ok(file) = holosmith_core::project::read(&root) else {
            continue;
        };
        let catalog = DeviceCatalog::from_bindings(&file.devices);
        let mut absent_reported: Vec<String> = Vec::new();

        for logical in catalog.logical_names() {
            let Some(binding) = catalog.binding(logical) else {
                continue;
            };
            if machine.device_present(&binding.path) {
                findings.push(Finding::pass(
                    Check::Device,
                    format!(
                        "device `{logical}` in project `{project}` maps to {}, which is present on this machine{}",
                        binding.path.display(),
                        match &binding.projects {
                            Some(projects) if !projects.is_empty() => {
                                format!(" and approved for {}", projects.join(", "))
                            }
                            _ => String::new(),
                        }
                    ),
                ));
            } else {
                absent_reported.push(logical.to_string());
                findings.push(catalogue_problem(
                    depth,
                    Check::Device,
                    format!(
                        "device `{logical}` in project `{project}` is mapped to {}, which is not present on this machine: plug it in and resume or recreate the session, or remove `{logical}` under [devices] in the project's holosmith.toml (devices are attached when a container is created)",
                        binding.path.display()
                    ),
                ));
            }
        }

        let mut requested: Vec<holosmith_core::device::DeviceName> = file.session.devices.clone();
        for companion in &file.companions {
            requested.extend(companion.devices.iter().cloned());
        }
        requested.sort();
        requested.dedup();
        for device in requested {
            match catalog.resolve_in(device.as_str(), &project, &filesystem) {
                Ok(_) => {}
                Err(error) if error.code == "device_absent" => {
                    if !absent_reported.iter().any(|name| name == device.as_str()) {
                        absent_reported.push(device.as_str().to_string());
                        findings.push(catalogue_problem(
                            depth,
                            Check::Device,
                            format!(
                                "project `{project}` requests device `{}`: {}",
                                device.as_str(),
                                error.sentence
                            ),
                        ));
                    }
                }
                Err(error) => findings.push(catalogue_problem(
                    depth,
                    Check::Device,
                    format!(
                        "project `{project}` requests device `{}`: {}",
                        device.as_str(),
                        error.sentence
                    ),
                )),
            }
        }
    }
    findings
}
