//! The machine's container settings, shared by the broker and the controller.

use std::path::PathBuf;

use holosmith_core::config::{Config, LinearMcp};
use holosmith_core::container::Limits;

use crate::docker::cli::Docker;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSettings {
    /// The machine's projects root: `<projects>/.worktrees/<id>` and `<projects>/<project>` hang off it.
    pub projects_root: PathBuf,
    /// The machine's data root: `<data>/sessions/<id>/pi-home` is the agent's directory, which is
    /// a mount source, and `<data>/sessions/<id>/session.log` is where the launch line goes.
    ///
    /// It has to be a path the **daemon** can see, because that directory is bind-mounted into the
    /// container: a data root on a tmpfs the daemon does not share gives the agent an empty directory and no
    /// error (the same fact ADR-0035 records for the projects root).
    pub data_root: PathBuf,
    /// The base image's tag: `base_image`, Holosmith's own image or one a machine named. A session runs it when its
    /// project carries no recipe of its own, and a project's own recipe extends it ([`crate::projects::projectimage`]).
    pub image: String,
    /// The daemon's address, as `docker -H` takes it; `None` is the CLI's own default.
    pub docker_host: Option<String>,
    pub limits: Limits,
    /// How much of Linear the session's agent is configured with, from `[linear] mcp`.
    ///
    /// The backend writes `pi-home/mcp.json` from it on every start and removes the file when it is `off`
    /// ([`crate::mcpproxy::client_config`]), which is why the mode is a setting a container's start reads rather
    /// than a value the file's writer asks for again (ADR-0100).
    pub mcp: LinearMcp,
    /// The agent's own deadlines, from the config's `[agent]` section.
    ///
    /// The backend renders them into `pi-home/extensions/subagent/config.json` on every start where the delegation
    /// extension reads them ([`crate::agent::subagent_config`]). A setting rather than a constant because a
    /// delegated piece of work may reasonably take longer than an hour on one machine and not on another, and every
    /// session on a machine is configured the same way. It is `agent_config` rather than `agent` because
    /// [`Mounts::agent`] is already named for the agent **directory** a session's container mounts.
    pub agent_config: holosmith_core::config::Agent,
    /// The machine build cache's size cap, from `machine_build_cache_gb`; `0` is off.
    pub machine_build_cache_gb: u64,
    /// The mounted session build cache root, set only by the CLI at the session boundary from
    /// `HOLOSMITH_BUILD_CACHE`; broker and ordinary host builds leave it `None`.
    ///
    /// Keeping this on the settings rather than reading the process environment inside a build plan means an
    /// ambient variable in a test or an unrelated host build cannot silently switch that build to session mode.
    pub session_build_cache: Option<PathBuf>,
}

impl ContainerSettings {
    /// The settings for a machine whose two roots are `projects_root` and `data_root`, everything else
    /// default.
    ///
    /// Both roots are arguments rather than defaults: the config's default data root is `<root>/data`,
    /// and a test that built a machine from the defaults would create a directory a real deployment owns.
    /// The numbers come from [`Config::default`] rather than from a second copy, so a test that builds a
    /// machine this way is testing the same limits a served one would use.
    pub fn at(projects_root: impl Into<PathBuf>, data_root: impl Into<PathBuf>) -> Self {
        let mut settings = Self::of(&Config::default());
        settings.projects_root = projects_root.into();
        settings.data_root = data_root.into();
        settings
    }

    /// The same settings on another projects root, for a test that builds its own.
    pub fn with_projects_root(mut self, projects_root: impl Into<PathBuf>) -> Self {
        self.projects_root = projects_root.into();
        self
    }

    /// The machine's settings as the config file spells them.
    pub fn of(config: &Config) -> Self {
        Self {
            projects_root: config.projects_root.clone(),
            data_root: config.data_root.clone(),
            image: config.base_image.clone(),
            docker_host: config.docker_host.clone(),
            limits: Limits {
                cpus: config.container_cpus,
                memory_mb: config.container_memory_mb,
                pids: config.container_pids,
            },
            mcp: config.linear.mcp,
            agent_config: config.agent.clone(),
            machine_build_cache_gb: config.machine_build_cache_gb,
            session_build_cache: None,
        }
    }

    /// The `docker` CLI pointed at this machine's daemon.
    pub fn docker(&self) -> Docker {
        Docker::new(self.docker_host.clone())
    }
}
