//! Companion container run arguments.

use holosmith_core::broker_protocol::{CompanionRequest, MountSpec};
use holosmith_core::container::{Limits, SessionShape};

use crate::policy::Refusal;
use crate::policy::companion::ValidatedCompanion;
use crate::settings::Settings;

pub use holosmith_core::container::COMPANION_PREFIX as NAME_PREFIX;

/// The container-name prefix every companion of one session carries: `c_<session_id>_`.
///
/// The list/stop/remove lifecycle names a session's companions by this prefix, and [`container_name`] composes
/// every name under it, so one session's companions cannot be mistaken for another's or for the session container.
pub fn session_prefix(session_id: &str) -> String {
    holosmith_core::container::companion_session_prefix(session_id)
}

/// One companion's container name: `c_<session_id>_<companion>`.
pub fn container_name(session_id: &str, companion: &str) -> String {
    holosmith_core::container::companion_name(session_id, companion)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionContainer {
    pub name: String,
    pub network: String,
    pub alias: String,
    pub image: String,
    pub session_id: String,
    pub mounts: Vec<MountSpec>,
    pub shape: SessionShape,
    pub request: CompanionRequest,
    pub validated: ValidatedCompanion,
}

impl CompanionContainer {
    pub fn build(
        settings: &Settings,
        session_id: &str,
        image: String,
        validated: ValidatedCompanion,
        request: CompanionRequest,
    ) -> Result<Self, Refusal> {
        let name = container_name(session_id, &validated.companion.name);
        let network = crate::policy::networks::session_network_name(session_id)?;
        let limits = Limits {
            cpus: settings.config.container_cpus,
            memory_mb: settings.config.container_memory_mb,
            pids: settings.config.container_pids,
        };
        Ok(Self {
            name,
            network,
            alias: validated.companion.name.clone(),
            image,
            session_id: session_id.to_string(),
            mounts: request.mounts.clone(),
            shape: SessionShape::of(&settings.config.data_root, limits),
            request,
            validated,
        })
    }

    pub fn run_args(&self) -> Vec<String> {
        let mut arguments = vec![
            "run".to_string(),
            "--detach".to_string(),
            "--rm".to_string(),
            "--init".to_string(),
        ];
        arguments.push("--name".to_string());
        arguments.push(self.name.clone());
        arguments.push("--network".to_string());
        arguments.push(self.network.clone());
        arguments.push("--network-alias".to_string());
        arguments.push(self.alias.clone());
        arguments.extend(self.shape.hardening());
        arguments.extend(self.shape.limit_flags());
        arguments.extend(self.shape.identity());
        if self.validated.runtime.host != holosmith_core::runtime::DEFAULT_RUNTIME {
            arguments.push("--runtime".to_string());
            arguments.push(self.validated.runtime.host.clone());
        }
        for device in &self.validated.devices {
            arguments.push("--device".to_string());
            arguments.push(format!(
                "{}:{}",
                device.path.display(),
                device.path.display()
            ));
            if let Some(gid) = device.gid {
                arguments.push("--group-add".to_string());
                arguments.push(gid.to_string());
            }
        }
        arguments.push("--env".to_string());
        arguments.push(format!(
            "{}={}",
            holosmith_core::container::SESSION_ID_ENV,
            self.session_id
        ));
        for mount in &self.mounts {
            arguments.push("-v".to_string());
            let host = mount.host.display();
            let at = mount.at.display();
            arguments.push(if mount.read_only {
                format!("{host}:{at}:ro")
            } else {
                format!("{host}:{at}")
            });
        }
        arguments.push(self.image.clone());
        arguments
    }
}
