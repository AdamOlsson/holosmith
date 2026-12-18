//! The controller's view of the shared container values: settings, names, mounts and shapes.
//!
//! The broker composes every Docker argument vector; this module carries only what the controller reads when it
//! names a session or prepares the host paths a request describes.

use std::path::{Path, PathBuf};

pub use holosmith_core::container::*;

pub use holosmith_core::config::LinearMcp;

/// The machine's container settings the controller needs to name sessions and prepare their host paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSettings {
    pub projects_root: PathBuf,
    pub data_root: PathBuf,
    pub image: String,
    pub limits: Limits,
    pub mcp: LinearMcp,
    pub agent_config: holosmith_core::config::Agent,
}

impl ContainerSettings {
    pub fn at(projects_root: impl Into<PathBuf>, data_root: impl Into<PathBuf>) -> Self {
        let mut settings = Self::of(&holosmith_core::config::Config::default());
        settings.projects_root = projects_root.into();
        settings.data_root = data_root.into();
        settings
    }

    pub fn with_projects_root(mut self, projects_root: impl Into<PathBuf>) -> Self {
        self.projects_root = projects_root.into();
        self
    }

    pub fn of(config: &holosmith_core::config::Config) -> Self {
        Self {
            projects_root: config.projects_root.clone(),
            data_root: config.data_root.clone(),
            image: config.base_image.clone(),
            limits: Limits {
                cpus: config.container_cpus,
                memory_mb: config.container_memory_mb,
                pids: config.container_pids,
            },
            mcp: config.linear.mcp,
            agent_config: config.agent.clone(),
        }
    }
}

/// The fixed name of a session's private network: `agents_<id>`.
pub fn session_network(session_id: &str) -> String {
    network_name(session_id)
}

/// The fixed name of a session's container: `s_<id>`.
pub fn session_container(session_id: &str) -> String {
    container_name(session_id)
}

/// The two host paths a session's mounts need, kept here only for path checks.
pub fn mounts_for(
    settings: &ContainerSettings,
    project: &str,
    session_id: &str,
    home: PathBuf,
    helper: &Path,
) -> Mounts {
    let worktree = settings.projects_root.join(".worktrees").join(session_id);
    let repository = settings.projects_root.join(project);
    Mounts::of(&WorktreePaths::new(&worktree, &repository), home, helper)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_session_and_proxy_name_is_fixed() {
        assert_eq!(session_container("0123456789abcdef"), "s_0123456789abcdef");
        assert_eq!(
            session_network("0123456789abcdef"),
            "agents_0123456789abcdef"
        );
        assert_eq!(container_name("0123456789abcdef"), "s_0123456789abcdef");
        assert_eq!(network_name("0123456789abcdef"), "agents_0123456789abcdef");
        assert_eq!(PROXY_NAME, "egress-proxy");
        assert_eq!(PINNED_PROXY_NAME, "pinned-proxy");
        assert_eq!(PROXY_NAME, PROXY_ALIAS);
    }
}
