//! The session container's run arguments.

use std::path::{Path, PathBuf};

use holosmith_core::broker_protocol::{MountSpec, SessionRequest};
use holosmith_core::container::{
    GIT_CONFIG_ENV, GIT_CONFIG_FILE, Limits, Mount, Mounts, PINNED_PROXY_ENV, PROXY_ENV,
    ResourceSource, SESSION_ID_ENV, SessionLaunch, SessionShape, TERM_ENV, TERM_VALUE,
    WorktreePaths, bind_mount_argument, pinned_proxy_url, proxy_url, resource_at,
};
use holosmith_core::pty_protocol;

use crate::policy::Refusal;
use crate::policy::devices::ResolvedDevice;
use crate::policy::runtimes::RuntimeRef;
use crate::policy::session::{ValidatedSession, worktree_path};
use crate::settings::Settings;

pub const HOME: &str = "pi-home";
pub const SUBAGENTS: &str = "/usr/local/lib/node_modules/pi-subagents";
pub const PROGRAM: [&str; 3] = ["pi", "--approve", "--continue"];
pub const ENVIRONMENT: [(&str, &str); 4] = [
    ("NO_PROXY", "key-proxy,mcp-proxy"),
    ("PI_OFFLINE", "1"),
    ("PI_SKIP_VERSION_CHECK", "1"),
    ("PI_TELEMETRY", "0"),
];

/// One composed session container: the shared shape, mounts and launch command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionContainer {
    pub image: String,
    pub name: String,
    pub session_id: String,
    pub network: String,
    pub home: PathBuf,
    pub model: String,
    pub thinking: String,
    pub mounts: Mounts,
    pub cache_mounts: Vec<Mount>,
    pub explicit_mounts: Vec<MountSpec>,
    pub resources: Vec<ResourceSource>,
    pub shape: SessionShape,
    pub runtime: RuntimeRef,
    pub docker_dir: PathBuf,
    pub devices: Vec<ResolvedDevice>,
}

impl SessionContainer {
    /// A session container from already-resolved values.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        image: String,
        name: String,
        network: String,
        session_id: String,
        home: PathBuf,
        model: String,
        thinking: String,
        mounts: Mounts,
        explicit_mounts: Vec<MountSpec>,
        resources: Vec<ResourceSource>,
        shape: SessionShape,
        runtime: RuntimeRef,
        docker_dir: PathBuf,
        devices: Vec<ResolvedDevice>,
    ) -> Self {
        Self {
            image,
            name,
            network,
            session_id,
            home,
            model,
            thinking,
            mounts,
            cache_mounts: Vec::new(),
            explicit_mounts,
            resources,
            shape,
            runtime,
            docker_dir,
            devices,
        }
    }

    /// Compose the semantic broker request's session container, refusing a bad name or network.
    pub fn from_request(
        settings: &Settings,
        request: &SessionRequest,
        validated: &ValidatedSession,
        image: String,
    ) -> Result<Self, Refusal> {
        let (worktree_path, repository) =
            worktree_path(settings, &request.project, &request.session_id);
        let worktree = WorktreePaths::new(&worktree_path, &repository);
        let home = settings
            .config
            .data_root
            .join("sessions")
            .join(&request.session_id)
            .join(HOME);
        let limits = Limits {
            cpus: settings.config.container_cpus,
            memory_mb: settings.config.container_memory_mb,
            pids: settings.config.container_pids,
        };
        let shape = SessionShape::of(&settings.config.data_root, limits);
        let docker_dir = holosmith_core::container::session_docker_dir(
            &settings.config.data_root,
            &request.session_id,
        );
        let launch = SessionLaunch::of(&validated.runtime);
        let cache_mounts = crate::images::machine_cache::session_mounts(
            &settings.config.data_root,
            &request.session_id,
            &request.project,
            settings.config.machine_build_cache_gb > 0,
            launch,
        );
        Ok(Self {
            image,
            name: crate::policy::networks::session_container_name(&request.session_id)?,
            session_id: request.session_id.clone(),
            network: crate::policy::networks::session_network_name(&request.session_id)?,
            home: home.clone(),
            model: request.model.clone(),
            thinking: request.thinking.clone(),
            mounts: Mounts::of(&worktree, home, &request.helper),
            cache_mounts,
            explicit_mounts: request.mounts.clone(),
            resources: request.resources.clone(),
            shape,
            runtime: validated.runtime.clone(),
            docker_dir,
            devices: validated.devices.clone(),
        })
    }

    /// The same session container with no host devices attached, for the create retry after a device refusal.
    pub fn without_devices(mut self) -> Self {
        self.devices.clear();
        self
    }

    /// This session's launch shape, from the shared runtime predicate.
    pub fn launch(&self) -> SessionLaunch {
        SessionLaunch::of(&self.runtime)
    }

    pub fn run_args(&self, subagents: bool) -> Vec<String> {
        let launch = self.launch();
        let mut arguments = vec!["run".to_string()];
        arguments.extend(self.shape.lifecycle());
        arguments.push("--name".to_string());
        arguments.push(self.name.clone());
        arguments.push("--network".to_string());
        arguments.push(self.network.clone());
        arguments.extend(self.shape.hardening());
        arguments.push("--env".to_string());
        arguments.push(format!("{SESSION_ID_ENV}={}", self.session_id));
        arguments.extend(self.shape.limit_flags());
        arguments.extend(self.shape.identity_for(launch));
        if self.runtime.host != holosmith_core::runtime::DEFAULT_RUNTIME {
            arguments.push("--runtime".to_string());
            arguments.push(self.runtime.host.clone());
        }
        for device in &self.devices {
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
        arguments.push(format!("PI_CODING_AGENT_DIR={}", self.home.display()));
        arguments.push("--env".to_string());
        arguments.push(format!("{TERM_ENV}={TERM_VALUE}"));
        arguments.push("--env".to_string());
        arguments.push(format!(
            "{GIT_CONFIG_ENV}={}",
            self.home.join(GIT_CONFIG_FILE).display()
        ));
        for (name, value) in ENVIRONMENT {
            arguments.push("--env".to_string());
            arguments.push(format!("{name}={value}"));
        }
        arguments.push("--env".to_string());
        arguments.push(format!("{PROXY_ENV}={}", proxy_url(&self.session_id)));
        arguments.push("--env".to_string());
        arguments.push(format!("{PINNED_PROXY_ENV}={}", pinned_proxy_url()));
        arguments.extend(self.mounts.arguments());
        if launch == SessionLaunch::Sysbox {
            arguments.push("-v".to_string());
            arguments.push(format!("{}:/var/lib/docker", self.docker_dir.display()));
        }
        for mount in &self.cache_mounts {
            arguments.push("-v".to_string());
            arguments.push(mount.argument());
        }
        for mount in &self.explicit_mounts {
            arguments.push("-v".to_string());
            let host = mount.host.display();
            let at = mount.at.display();
            arguments.push(if mount.read_only {
                format!("{host}:{at}:ro")
            } else {
                format!("{host}:{at}")
            });
        }
        for source in &self.resources {
            let at = resource_at(&self.home, source.kind, source.index);
            arguments.push("--mount".to_string());
            arguments.push(bind_mount_argument(&source.host, &at, false));
        }
        arguments.push(self.image.clone());
        let mut inner = command(
            &self.mounts.helper.at,
            &self.model,
            &self.thinking,
            subagents,
        );
        for source in &self.resources {
            inner.push(source.kind.flag().to_string());
            inner.push(
                resource_at(&self.home, source.kind, source.index)
                    .display()
                    .to_string(),
            );
        }
        if launch == SessionLaunch::Sysbox {
            arguments.extend(session_init_command(&self.mounts.helper.at, inner));
        } else {
            arguments.extend(inner);
        }
        arguments
    }
}

/// A Sysbox session's outer command: `session-init` starts the inner daemon and then execs the pty helper command.
pub fn session_init_command(helper: &Path, inner: Vec<String>) -> Vec<String> {
    let mut command = vec![
        helper.display().to_string(),
        "session-init".to_string(),
        "--".to_string(),
    ];
    command.extend(inner);
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use holosmith_core::container::Limits;

    #[test]
    fn image_run_stays_the_default_runtime_shape_with_no_project_session_runtime_or_devices() {
        let run = ImageRun {
            image: "hs-demo:abc".to_string(),
            work: PathBuf::from("/srv/project"),
            command: vec!["true".to_string()],
            shape: SessionShape::of(Path::new("/nonexistent"), Limits::default()),
        };
        let arguments = run.run_args();
        assert!(
            !arguments.iter().any(|word| word == "--runtime"),
            "image run applied a runtime: {arguments:?}"
        );
        assert!(
            !arguments
                .iter()
                .any(|word| word == "--device" || word == "--group-add"),
            "image run applied a device: {arguments:?}"
        );
    }

    #[test]
    fn a_sysbox_session_runs_session_init_as_root_and_mounts_its_inner_docker_storage() {
        let runtime = RuntimeRef {
            logical: holosmith_core::runtime::RuntimeName::parse("sysbox").expect("valid"),
            host: holosmith_core::runtime::SYSBOX_RUNTIME.to_string(),
        };
        let home = PathBuf::from("/data/sessions/0123456789abcdef/pi-home");
        let helper = Path::new("/usr/local/bin/holosmith");
        let container = SessionContainer {
            image: "hs-demo:digest".to_string(),
            name: "s_0123456789abcdef".to_string(),
            network: "agents_0123456789abcdef".to_string(),
            session_id: "0123456789abcdef".to_string(),
            home: home.clone(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            mounts: Mounts::of(
                &WorktreePaths::new(
                    Path::new("/projects/.worktrees/0123456789abcdef"),
                    Path::new("/projects/demo"),
                ),
                home,
                helper,
            ),
            cache_mounts: Vec::new(),
            explicit_mounts: Vec::new(),
            resources: Vec::new(),
            shape: holosmith_core::container::SessionShape {
                limits: Limits::default(),
                user: Some((1000, 1000)),
            },
            runtime,
            docker_dir: PathBuf::from("/data/sessions/0123456789abcdef/docker"),
            devices: Vec::new(),
        };
        let arguments = container.run_args(false);
        assert_eq!(
            flag_value(&arguments, "--runtime").as_deref(),
            Some(holosmith_core::runtime::SYSBOX_RUNTIME)
        );
        assert_eq!(flag_value(&arguments, "--user").as_deref(), Some("0:0"));
        assert!(!arguments.iter().any(|word| word == "--privileged"));
        assert!(
            all_flag_values(&arguments, "-v")
                .iter()
                .any(|mount| mount == "/data/sessions/0123456789abcdef/docker:/var/lib/docker"),
            "the sysbox session did not mount its inner Docker storage: {arguments:?}"
        );
        let image_at = arguments
            .iter()
            .position(|word| word == "hs-demo:digest")
            .expect("image");
        assert_eq!(
            &arguments[image_at + 1..image_at + 5],
            [
                "/usr/local/bin/holosmith",
                "session-init",
                "--",
                "/usr/local/bin/holosmith"
            ]
        );
        assert_eq!(arguments[image_at + 5], "pty");
        assert!(!arguments.iter().any(|word| word == "--entrypoint"));
    }

    fn flag_value(arguments: &[String], flag: &str) -> Option<String> {
        arguments
            .windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
    }

    fn all_flag_values(arguments: &[String], flag: &str) -> Vec<String> {
        arguments
            .windows(2)
            .filter(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
            .collect()
    }
}

/// The command a session's container runs, after the image: the helper, its protocol, and pi on the terminal it owns.
pub fn command(helper: &Path, model: &str, thinking: &str, subagents: bool) -> Vec<String> {
    let mut command = vec![
        helper.display().to_string(),
        "pty".to_string(),
        "--protocol".to_string(),
        pty_protocol::PROTOCOL.to_string(),
        "--".to_string(),
    ];
    command.extend(PROGRAM.map(str::to_string));
    if subagents {
        command.push("-e".to_string());
        command.push(SUBAGENTS.to_string());
    }
    command.push("--model".to_string());
    command.push(model.to_string());
    command.push("--thinking".to_string());
    command.push(thinking.to_string());
    command
}

/// One `holosmith image run`: a project's image, one writable directory and the command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRun {
    pub image: String,
    pub work: PathBuf,
    pub command: Vec<String>,
    pub shape: SessionShape,
}

impl ImageRun {
    pub fn run_args(&self) -> Vec<String> {
        let mut arguments = vec!["run".to_string()];
        arguments.extend(self.shape.arguments());
        arguments.push("--network".to_string());
        arguments.push("none".to_string());
        arguments.push("-v".to_string());
        arguments.push(
            holosmith_core::container::Mount {
                host: self.work.clone(),
                at: PathBuf::from(holosmith_core::container::WORKDIR),
                read_only: false,
                source: holosmith_core::container::Source::Directory,
            }
            .argument(),
        );
        arguments.push(self.image.clone());
        arguments.extend(self.command.iter().cloned());
        arguments
    }
}
