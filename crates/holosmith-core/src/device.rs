//! Logical device declarations requested by a project file, and the project's catalogue of approved bindings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::runtime::CatalogError;

/// A logical device name, as a project file declares it.
///
/// The name is a logical request, never a host path: the project's `[devices]` catalogue maps it to a stable host
/// device path and group. It is lowercase ASCII letters, digits, `-` and `_`, starting with a lowercase letter, at
/// most 64 characters.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct DeviceName(String);

impl DeviceName {
    /// Parse and validate a logical device name.
    pub fn parse(name: &str) -> Result<Self, String> {
        crate::project::logical_name_problem("device", name)
            .map_or_else(|| Ok(Self(name.to_string())), Err)
    }

    /// The name as written in a project file.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for DeviceName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why `devices` may not be listed, or `None` when every entry is unique.
pub fn duplicate_device_problem(devices: &[DeviceName]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for device in devices {
        if !seen.insert(device.as_str()) {
            return Some(format!("{:?} is listed twice", device.as_str()));
        }
    }
    None
}

/// One approved host device binding for a logical name, as the project file's `[devices]` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceBinding {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<String>>,
}

impl DeviceBinding {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            gid: None,
            projects: None,
        }
    }

    pub fn gid(mut self, gid: u32) -> Self {
        self.gid = Some(gid);
        self
    }

    /// Restrict this logical device to a set of project names.
    pub fn restricted_to(mut self, projects: Vec<String>) -> Self {
        self.projects = Some(projects);
        self
    }

    /// Whether `project` may use this binding.
    pub fn allows(&self, project: &str) -> bool {
        self.projects
            .as_ref()
            .is_none_or(|projects| projects.iter().any(|allowed| allowed == project))
    }
}

/// A resolved device binding the container builder passes to Docker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDevice {
    pub logical: DeviceName,
    pub path: PathBuf,
    pub gid: Option<u32>,
}

/// The host filesystem question a device resolution needs, so tests can answer it without `/dev`.
pub trait DeviceFilesystem {
    fn present(&self, path: &Path) -> bool;
}

/// The real host adapter: a mapping is available when its path exists.
#[derive(Debug, Clone, Copy, Default)]
pub struct HostDeviceFilesystem;

impl DeviceFilesystem for HostDeviceFilesystem {
    fn present(&self, path: &Path) -> bool {
        path.exists()
    }
}

/// The project's catalogue of logical device names, built from its `[devices]` table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceCatalog {
    bindings: BTreeMap<String, DeviceBinding>,
}

impl DeviceCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build the catalogue from a project file's approved device bindings.
    pub fn from_bindings(bindings: &BTreeMap<DeviceName, DeviceBinding>) -> Self {
        let mut catalog = Self::new();
        for (logical, binding) in bindings {
            catalog
                .bindings
                .insert(logical.as_str().to_string(), binding.clone());
        }
        catalog
    }

    pub fn with(mut self, logical: impl Into<String>, binding: DeviceBinding) -> Self {
        self.bindings.insert(logical.into(), binding);
        self
    }

    /// Resolve and validate one logical device for `project` against the host filesystem.
    pub fn resolve(&self, requested: &str, project: &str) -> Result<ResolvedDevice, CatalogError> {
        self.resolve_in(requested, project, &HostDeviceFilesystem)
    }

    /// Resolve and validate one logical device for `project` against `filesystem`.
    pub fn resolve_in(
        &self,
        requested: &str,
        project: &str,
        filesystem: &dyn DeviceFilesystem,
    ) -> Result<ResolvedDevice, CatalogError> {
        let (logical, binding) = self.configured_in(requested, project)?;
        resolve_present(logical, binding, filesystem)
    }

    /// Resolve and validate one logical device's configuration, without probing the host filesystem.
    fn configured_in<'a>(
        &'a self,
        requested: &str,
        project: &str,
    ) -> Result<(DeviceName, &'a DeviceBinding), CatalogError> {
        let logical = DeviceName::parse(requested)
            .map_err(|error| CatalogError::new("invalid_device", error))?;
        let Some(binding) = self.bindings.get(logical.as_str()) else {
            let known = self
                .bindings
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let known = if known.is_empty() {
                "none".to_string()
            } else {
                known
            };
            return Err(CatalogError::new(
                "unknown_device",
                format!(
                    "the device `{}` is not mapped in the project's holosmith.toml (mapped devices: {known}); add it under [devices]",
                    logical.as_str()
                ),
            ));
        };
        if !binding.allows(project) {
            return Err(CatalogError::new(
                "device_not_allowed",
                format!(
                    "the device `{}` is not approved for the project `{project}`",
                    logical.as_str()
                ),
            ));
        }
        Ok((logical, binding))
    }

    /// Resolve every requested logical device, in request order, against the host filesystem.
    pub fn resolve_all(
        &self,
        requested: &[String],
        project: &str,
    ) -> Result<Vec<ResolvedDevice>, CatalogError> {
        self.resolve_all_in(requested, project, &HostDeviceFilesystem)
    }

    /// Resolve every requested logical device, in request order, against `filesystem`.
    ///
    /// Every name's configuration is validated before any presence check, so a config refusal is never hidden by
    /// an absent device that would have triggered a fallback.
    pub fn resolve_all_in(
        &self,
        requested: &[String],
        project: &str,
        filesystem: &dyn DeviceFilesystem,
    ) -> Result<Vec<ResolvedDevice>, CatalogError> {
        let configured = requested
            .iter()
            .map(|name| self.configured_in(name, project))
            .collect::<Result<Vec<_>, _>>()?;
        configured
            .into_iter()
            .map(|(logical, binding)| resolve_present(logical, binding, filesystem))
            .collect()
    }

    /// The logical names this catalogue maps, sorted.
    pub fn logical_names(&self) -> impl Iterator<Item = &str> {
        self.bindings.keys().map(String::as_str)
    }

    /// One logical device's configured binding, if any.
    pub fn binding(&self, logical: &str) -> Option<&DeviceBinding> {
        self.bindings.get(logical)
    }
}

fn resolve_present(
    logical: DeviceName,
    binding: &DeviceBinding,
    filesystem: &dyn DeviceFilesystem,
) -> Result<ResolvedDevice, CatalogError> {
    if !filesystem.present(&binding.path) {
        return Err(absent_error(&logical, binding));
    }
    Ok(ResolvedDevice {
        logical,
        path: binding.path.clone(),
        gid: binding.gid,
    })
}

fn absent_error(logical: &DeviceName, binding: &DeviceBinding) -> CatalogError {
    CatalogError::new(
        "device_absent",
        format!(
            "the device `{}` is mapped to {}, which is not present on this machine (devices are attached at container create, so plug it in and resume or recreate the session)",
            logical.as_str(),
            binding.path.display()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeFilesystem {
        present: Vec<PathBuf>,
    }

    impl DeviceFilesystem for FakeFilesystem {
        fn present(&self, path: &Path) -> bool {
            self.present.iter().any(|known| known == path)
        }
    }

    #[test]
    fn a_logical_device_name_parses_and_prints_itself() {
        let name = DeviceName::parse("esp32").expect("a lowercase logical name is valid");
        assert_eq!(name.as_str(), "esp32");
        assert_eq!(name.to_string(), "esp32");
    }

    #[test]
    fn a_logical_device_name_refuses_empty_uppercase_spaces_and_paths() {
        for bad in ["", "ESP32", "bad name", "/dev/ttyUSB0", "-device"] {
            let error = DeviceName::parse(bad).expect_err(bad);
            assert!(error.contains("device"), "{error}");
        }
    }

    #[test]
    fn unknown_absent_and_restricted_devices_are_refused() {
        let catalog = DeviceCatalog::new()
            .with("present", DeviceBinding::new("/dev/null"))
            .with("missing", DeviceBinding::new("/definitely/not/here"))
            .with(
                "only-a",
                DeviceBinding::new("/dev/null").restricted_to(vec!["a".to_string()]),
            );
        let fs = HostDeviceFilesystem;
        assert!(catalog.resolve_in("present", "a", &fs).is_ok());
        assert_eq!(
            catalog
                .resolve_in("nope", "a", &fs)
                .expect_err("unknown")
                .code,
            "unknown_device"
        );
        assert_eq!(
            catalog
                .resolve_in("/dev/null", "a", &fs)
                .expect_err("bad name")
                .code,
            "invalid_device"
        );
        assert_eq!(
            catalog
                .resolve_in("missing", "a", &fs)
                .expect_err("absent")
                .code,
            "device_absent"
        );
        assert_eq!(
            catalog
                .resolve_in("only-a", "b", &fs)
                .expect_err("restricted")
                .code,
            "device_not_allowed"
        );
        assert!(catalog.resolve_in("only-a", "a", &fs).is_ok());
    }

    #[test]
    fn the_fake_filesystem_drives_absence_and_group_binding() {
        let fs = FakeFilesystem {
            present: vec![PathBuf::from("/dev/ttyUSB0")],
        };
        let catalog =
            DeviceCatalog::new().with("esp32", DeviceBinding::new("/dev/ttyUSB0").gid(993));
        let resolved = catalog
            .resolve_in("esp32", "demo", &fs)
            .expect("present in the fake");
        assert_eq!(resolved.path, Path::new("/dev/ttyUSB0"));
        assert_eq!(resolved.gid, Some(993));

        let absent = catalog.resolve_in(
            "esp32",
            "demo",
            &FakeFilesystem {
                present: Vec::new(),
            },
        );
        assert_eq!(absent.expect_err("absent").code, "device_absent");
    }

    #[test]
    fn configuration_errors_win_over_absence_for_mixed_requests() {
        let catalog = DeviceCatalog::new()
            .with("absent", DeviceBinding::new("/definitely/not/here"))
            .with(
                "restricted",
                DeviceBinding::new("/dev/null").restricted_to(vec!["a".to_string()]),
            );
        let fs = FakeFilesystem {
            present: Vec::new(),
        };
        let unknown = catalog
            .resolve_all_in(&["absent".to_string(), "unknown".to_string()], "a", &fs)
            .expect_err("unknown device");
        assert_eq!(unknown.code, "unknown_device");
        let restricted = catalog
            .resolve_all_in(&["restricted".to_string(), "absent".to_string()], "b", &fs)
            .expect_err("restricted device");
        assert_eq!(restricted.code, "device_not_allowed");
    }

    #[test]
    fn resolve_all_preserves_requested_order() {
        let catalog = DeviceCatalog::new()
            .with("esp32", DeviceBinding::new("/dev/ttyUSB0"))
            .with("camera", DeviceBinding::new("/dev/video0"));
        let fs = FakeFilesystem {
            present: vec![PathBuf::from("/dev/ttyUSB0"), PathBuf::from("/dev/video0")],
        };
        let resolved = catalog
            .resolve_all_in(&["camera".to_string(), "esp32".to_string()], "demo", &fs)
            .expect("both present");
        let names: Vec<_> = resolved.iter().map(|d| d.logical.as_str()).collect();
        assert_eq!(names, ["camera", "esp32"]);
    }
}
