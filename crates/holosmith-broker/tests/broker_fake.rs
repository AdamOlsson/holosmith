//! Broker semantics and policy through the in-memory fake Docker adapter.
//!
//! Every request variant is driven at the broker seam, and every refusal the policy owns is asserted by its stable
//! code: a refusal is a sentence for an operator and never Docker's stderr or a raw argv.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use holosmith_broker::docker::{BuildSource, DockerCall, FakeDocker};
use holosmith_broker::policy::devices::DeviceBinding;
use holosmith_broker::policy::runtimes::RuntimeCatalog;
use holosmith_broker::{Broker, Settings};
use holosmith_core::broker_protocol::{
    CompanionRequest, ExistsSubject, InspectSubject, MountSource, MountSpec, NetworkKind,
    Operation, Outcome, ProxyKind, Reply, Request, SessionRequest, UPDATER_CONTAINER_NAME,
};
use holosmith_core::config::{Config, Egress, Linear, LinearMcp};

struct Machine {
    root: PathBuf,
    settings: Settings,
    fake: FakeDocker,
    broker: Broker,
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Machine {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "holosmith-broker-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let projects = root.join("projects");
        std::fs::create_dir_all(&data).expect("data root");
        std::fs::create_dir_all(&projects).expect("projects root");
        std::fs::create_dir_all(data.join("secrets")).expect("secrets dir");
        std::fs::write(data.join("secrets/keys.toml"), "").expect("keys file");
        let helper = root.join("holosmith");
        std::fs::write(&helper, b"#!/bin/sh\nexit 0\n").expect("helper file");
        std::fs::write(root.join("config.toml"), "").expect("config file");
        let deployment = root.join("deployment");
        let home = root.join("home");
        std::fs::create_dir_all(&deployment).expect("deployment checkout");
        std::fs::write(deployment.join("compose.yaml"), "name: holosmith\n").expect("compose file");
        std::fs::create_dir_all(deployment.join(".git")).expect(".git directory");
        std::fs::create_dir_all(&home).expect("home");
        let config = Config {
            data_root: data,
            projects_root: projects,
            base_image: "holosmith-base:test".to_string(),
            egress: Egress {
                allow: vec!["crates.io".to_string()],
            },
            linear: Linear {
                mcp: LinearMcp::ReadOnly,
            },
            ..Config::default()
        };
        let settings = Settings::new(config, helper).with_update_environment(deployment, home);
        let fake = FakeDocker::new();
        fake.insert_image("holosmith-updater:local");
        let broker = Broker::new(settings.clone(), Arc::new(fake.clone()));
        Self {
            root,
            settings,
            fake,
            broker,
        }
    }

    fn request(&self, id: u64, operation: Operation) -> Reply {
        self.broker.handle(Request { id, operation })
    }

    fn reconfigure(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.broker = Broker::new(self.settings.clone(), Arc::new(self.fake.clone()));
    }

    fn refused(&self, operation: Operation) -> (String, String) {
        match self.request(1, operation).outcome {
            Outcome::Refused { code, sentence, .. } => (code, sentence),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn project_with_recipe(&self, project: &str, recipe: &str) {
        let root = self.settings.config.projects_root.join(project);
        std::fs::create_dir_all(root.join("docker")).expect("recipe dir");
        std::fs::write(root.join("docker/Dockerfile"), recipe).expect("recipe file");
    }

    fn set_project_devices(&self, project: &str, bindings: &[(&str, DeviceBinding)]) {
        let root = self.settings.config.projects_root.join(project);
        std::fs::create_dir_all(&root).expect("project dir");
        let mut text = String::from("[devices]\n");
        for (logical, binding) in bindings {
            let mut fields = vec![format!("path = {:?}", binding.path.display().to_string())];
            if let Some(gid) = binding.gid {
                fields.push(format!("gid = {gid}"));
            }
            if let Some(projects) = &binding.projects {
                let list = projects
                    .iter()
                    .map(|project| format!("{project:?}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                fields.push(format!("projects = [{list}]"));
            }
            text.push_str(&format!("{logical} = {{ {} }}\n", fields.join(", ")));
        }
        std::fs::write(root.join("holosmith.toml"), text).expect("project file");
    }

    fn project_with_companion(
        &self,
        project: &str,
        companion: &str,
        recipe: &str,
    ) -> CompanionRequest {
        let root = self.settings.config.projects_root.join(project);
        std::fs::create_dir_all(root.join("docker")).expect("companion dir");
        std::fs::write(root.join(format!("docker/{companion}.Dockerfile")), recipe)
            .expect("companion recipe");
        CompanionRequest {
            name: companion.to_string(),
            dockerfile: format!("docker/{companion}.Dockerfile"),
            runtime: None,
            devices: Vec::new(),
            mounts: Vec::new(),
        }
    }

    fn prepare_session_mounts(&self, project: &str, id: &str) {
        let repository = self.settings.config.projects_root.join(project);
        std::fs::create_dir_all(repository.join(".git/hooks")).expect("git hooks");
        std::fs::write(repository.join(".git/config"), "").expect("git config");
        let worktree = self
            .settings
            .config
            .projects_root
            .join(".worktrees")
            .join(id);
        std::fs::create_dir_all(worktree).expect("worktree");
        let home = self
            .settings
            .config
            .data_root
            .join("sessions")
            .join(id)
            .join("pi-home");
        std::fs::create_dir_all(home).expect("pi-home");
    }

    fn session_request(&self, project: &str, id: &str) -> SessionRequest {
        self.prepare_session_mounts(project, id);
        SessionRequest {
            session_id: id.to_string(),
            project: project.to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            helper: self.settings.helper.clone(),
            runtime: None,
            devices: Vec::new(),
            subagents: true,
            mounts: Vec::new(),
            resources: Vec::new(),
        }
    }
}

fn run_args(fake: &FakeDocker, name: &str) -> Vec<String> {
    fake.calls()
        .into_iter()
        .find_map(|call| match call {
            DockerCall::CreateContainer {
                name: recorded,
                arguments,
            } if recorded == name => Some(arguments),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no container {name} was created: {:?}", fake.calls()))
}

fn last_run_args(fake: &FakeDocker, name: &str) -> Vec<String> {
    fake.calls()
        .into_iter()
        .filter_map(|call| match call {
            DockerCall::CreateContainer {
                name: recorded,
                arguments,
            } if recorded == name => Some(arguments),
            _ => None,
        })
        .next_back()
        .unwrap_or_else(|| panic!("no container {name} was created: {:?}", fake.calls()))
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

#[test]
fn ping_answers_pong() {
    let machine = Machine::new("ping");
    assert_eq!(machine.request(7, Operation::Ping), Reply::pong(7));
}

#[test]
fn ping_refuses_when_the_docker_daemon_is_down() {
    let machine = Machine::new("ping-down");
    machine.fake.fail_next("connection refused");
    match machine.request(8, Operation::Ping).outcome {
        Outcome::Refused { code, sentence, .. } => {
            assert_eq!(code, "docker_unavailable");
            assert!(sentence.contains("Docker daemon"), "{sentence}");
            assert!(!sentence.contains("connection refused"), "{sentence}");
        }
        other => panic!("expected a daemon refusal, got {other:?}"),
    }
}

#[test]
fn session_lifecycle_creates_starts_stops_and_removes_through_the_fake() {
    let machine = Machine::new("session");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let request = machine.session_request("demo", "0123456789abcdef");

    let reply = machine.request(1, Operation::CreateSession { session: request });
    match &reply.outcome {
        Outcome::Created { name, .. } => assert_eq!(name, "s_0123456789abcdef"),
        other => panic!("expected Created, got {other:?}"),
    }
    let arguments = run_args(&machine.fake, "s_0123456789abcdef");
    assert_eq!(arguments[0], "run");
    assert_eq!(
        flag_value(&arguments, "--name").as_deref(),
        Some("s_0123456789abcdef")
    );
    assert_eq!(
        flag_value(&arguments, "--network").as_deref(),
        Some("agents_0123456789abcdef")
    );
    assert_eq!(flag_value(&arguments, "--cap-drop").as_deref(), Some("ALL"));
    assert_eq!(
        flag_value(&arguments, "--security-opt").as_deref(),
        Some("no-new-privileges")
    );
    for forbidden in ["--privileged", "--cap-add", "--pid", "--ipc"] {
        assert!(
            !arguments.iter().any(|word| word == forbidden),
            "a forbidden flag reached the run args: {forbidden} in {arguments:?}"
        );
    }
    assert!(
        !arguments
            .windows(2)
            .any(|pair| pair[0] == "--network" && pair[1] == "host"),
        "host networking reached the run args: {arguments:?}"
    );
    let env = all_flag_values(&arguments, "--env");
    assert!(env.contains(&"HS_SESSION_ID=0123456789abcdef".to_string()));
    assert!(env.contains(&"HTTPS_PROXY=http://0123456789abcdef@egress-proxy:3128".to_string()));
    assert!(env.contains(&"HOLOSMITH_SESSION_PINNED_PROXY=http://pinned-proxy:3129".to_string()));
    assert!(env.contains(&"TERM=xterm-256color".to_string()));
    let home = machine
        .settings
        .config
        .data_root
        .join("sessions/0123456789abcdef/pi-home");
    let mut names: Vec<&str> = env
        .iter()
        .map(|entry| entry.split_once('=').expect("an env entry").0)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "GIT_CONFIG_GLOBAL",
            "HOLOSMITH_SESSION_PINNED_PROXY",
            "HS_SESSION_ID",
            "HTTPS_PROXY",
            "NO_PROXY",
            "PI_CODING_AGENT_DIR",
            "PI_OFFLINE",
            "PI_SKIP_VERSION_CHECK",
            "PI_TELEMETRY",
            "TERM",
        ],
        "the session environment is not the named allow-list: {env:?}"
    );
    assert!(
        env.contains(&format!(
            "GIT_CONFIG_GLOBAL={}",
            home.join("gitconfig").display()
        )),
        "the commit-author file is not named by GIT_CONFIG_GLOBAL: {env:?}"
    );
    assert!(env.contains(&format!("PI_CODING_AGENT_DIR={}", home.display())));
    for forbidden in [
        "SSH_AUTH_SOCK",
        "GIT_ASKPASS",
        "GIT_SSH_COMMAND",
        "GIT_CONFIG",
        "GIT_CREDENTIAL_HELPER",
        "ASKPASS",
    ] {
        assert!(
            !env.iter()
                .any(|entry| entry.starts_with(&format!("{forbidden}="))),
            "a credential variable reached the session: {forbidden} in {env:?}"
        );
    }
    let mounts = all_flag_values(&arguments, "-v");
    assert_eq!(mounts.len(), 6, "the six session mounts: {mounts:?}");
    assert!(mounts.iter().any(|mount| mount.ends_with(":/work")));
    assert!(mounts.iter().any(|mount| mount.ends_with(":ro")));
    assert!(
        arguments
            .iter()
            .any(|word| word == "hs-demo:" || word.starts_with("hs-demo:")),
        "the project's recipe image is missing: {arguments:?}"
    );

    match machine
        .request(
            2,
            Operation::StartSession {
                session_id: "0123456789abcdef".to_string(),
            },
        )
        .outcome
    {
        Outcome::Started { name } => assert_eq!(name, "s_0123456789abcdef"),
        other => panic!("expected Started, got {other:?}"),
    }
    assert!(machine.fake.container_running("s_0123456789abcdef"));
    match machine
        .request(
            3,
            Operation::StopSession {
                session_id: "0123456789abcdef".to_string(),
            },
        )
        .outcome
    {
        Outcome::Stopped { stopped } => assert!(stopped),
        other => panic!("expected Stopped, got {other:?}"),
    }
    assert!(!machine.fake.container_running("s_0123456789abcdef"));
    match machine
        .request(
            4,
            Operation::RemoveSession {
                session_id: "0123456789abcdef".to_string(),
            },
        )
        .outcome
    {
        Outcome::Ok => {}
        other => panic!("expected Ok, got {other:?}"),
    }
    assert!(!machine.fake.container_exists("s_0123456789abcdef"));
}

#[test]
fn networks_proxies_and_attachments_are_semantic() {
    let machine = Machine::new("proxies");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");

    // Ensure a session network twice: the second call reuses it and does not create twice.
    let network = NetworkKind::Session {
        session_id: "0123456789abcdef".to_string(),
    };
    assert!(matches!(
        machine
            .request(
                1,
                Operation::EnsureNetwork {
                    network: network.clone()
                }
            )
            .outcome,
        Outcome::Ok
    ));
    assert!(matches!(
        machine
            .request(
                2,
                Operation::EnsureNetwork {
                    network: network.clone()
                }
            )
            .outcome,
        Outcome::Ok
    ));
    let create_calls = machine
        .fake
        .calls()
        .into_iter()
        .filter(|call| matches!(call, DockerCall::CreateNetwork { .. }))
        .count();
    assert_eq!(
        create_calls, 1,
        "the second ensure created the network again"
    );
    assert!(machine.fake.network_exists("agents_0123456789abcdef"));
    assert_eq!(
        machine.fake.network_internal("agents_0123456789abcdef"),
        Some(true)
    );
    assert!(
        machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::CreateNetwork { name, internal: true } if name == "agents_0123456789abcdef"))
    );
    // The proxies are Compose-owned containers the broker attaches, never starts or replaces.
    machine.fake.insert_container("egress-proxy", true);
    machine.fake.insert_container("pinned-proxy", true);
    machine.fake.insert_container("key-proxy", false);

    // Attach and detach keep the fixed names and aliases.
    for (kind, name, alias) in [
        (ProxyKind::Egress, "egress-proxy", "egress-proxy"),
        (ProxyKind::Pinned, "pinned-proxy", "pinned-proxy"),
    ] {
        match machine
            .request(
                5,
                Operation::AttachProxy {
                    session_id: "0123456789abcdef".to_string(),
                    proxy: kind,
                },
            )
            .outcome
        {
            Outcome::Joined { joined } => assert!(joined),
            other => panic!("expected Joined, got {other:?}"),
        }
        assert_eq!(
            machine
                .fake
                .attachments("agents_0123456789abcdef")
                .get(name),
            Some(&alias.to_string())
        );
        match machine
            .request(
                6,
                Operation::DetachProxy {
                    session_id: "0123456789abcdef".to_string(),
                    proxy: kind,
                },
            )
            .outcome
        {
            Outcome::Joined { joined } => assert!(!joined),
            other => panic!("expected Joined false, got {other:?}"),
        }
        assert!(
            !machine
                .fake
                .attachments("agents_0123456789abcdef")
                .contains_key(name)
        );
    }

    // A proxy whose container is stopped or absent is a `proxy_unavailable` refusal, not a start.
    let (code, sentence) = machine.refused(Operation::AttachProxy {
        session_id: "0123456789abcdef".to_string(),
        proxy: ProxyKind::Key,
    });
    assert_eq!(code, "proxy_unavailable");
    assert!(
        sentence.contains("key-proxy") && sentence.contains("running"),
        "{sentence}"
    );

    assert!(matches!(
        machine
            .request(8, Operation::RemoveNetwork { network })
            .outcome,
        Outcome::Ok
    ));
    assert!(!machine.fake.network_exists("agents_0123456789abcdef"));
}

#[test]
fn project_and_companion_images_build_with_one_log_under_the_data_root() {
    let machine = Machine::new("images");
    machine.project_with_recipe(
        "demo",
        "ARG HOLOSMITH_BASE_IMAGE\nFROM ${HOLOSMITH_BASE_IMAGE}\n",
    );
    let companion = machine.project_with_companion(
        "demo",
        "firecracker",
        "ARG HOLOSMITH_BASE_IMAGE\nFROM ${HOLOSMITH_BASE_IMAGE}\n",
    );

    match machine
        .request(
            1,
            Operation::BuildProjectImage {
                project: "demo".to_string(),
                force: false,
            },
        )
        .outcome
    {
        Outcome::Built { sentence, images } => {
            assert!(sentence.contains("built"), "{sentence}");
            assert_eq!(images.len(), 1);
            assert!(images[0].starts_with("hs-demo:"), "{images:?}");
        }
        other => panic!("expected Built, got {other:?}"),
    }
    let builds = machine.fake.build_requests();
    let project_build = builds.last().expect("project build");
    assert_eq!(
        project_build.log.as_deref(),
        Some(
            machine
                .settings
                .config
                .data_root
                .join("images/hs-demo.log")
                .as_path()
        )
    );
    assert!(
        project_build
            .build_args
            .iter()
            .any(|(k, v)| k == "HOLOSMITH_BASE_IMAGE" && v == "holosmith-base:test"),
        "the project build did not pass the base argument: {:?}",
        project_build.build_args
    );
    assert!(project_build.log.as_ref().is_some_and(|log| log.exists()));
    assert_eq!(
        project_build.cache_to.as_deref(),
        Some(
            format!(
                "type=local,dest={},mode=max",
                machine
                    .settings
                    .config
                    .data_root
                    .join("cache/buildkit/projects/demo")
                    .display()
            )
            .as_str()
        ),
        "the project build did not export its own cache scope"
    );
    assert!(
        project_build.cache_from.is_empty(),
        "a first build imported a cache with no index: {:?}",
        project_build.cache_from
    );

    let companion_build = match machine
        .request(
            2,
            Operation::BuildCompanionImage {
                project: "demo".to_string(),
                companion: companion.clone(),
                force: true,
            },
        )
        .outcome
    {
        Outcome::Built { images, .. } => images[0].clone(),
        other => panic!("expected Built, got {other:?}"),
    };
    assert!(
        companion_build.starts_with("hs-demo-firecracker:"),
        "{companion_build}"
    );
    let request = machine
        .fake
        .build_requests()
        .last()
        .cloned()
        .expect("companion build");
    assert!(request.no_cache, "--force did not pass --no-cache");
    assert!(
        request.cache_from.is_empty(),
        "a forced build imported a cache: {:?}",
        request.cache_from
    );
    assert_eq!(
        request.cache_to.as_deref(),
        Some(
            format!(
                "type=local,dest={},mode=max",
                machine
                    .settings
                    .config
                    .data_root
                    .join("cache/buildkit/projects/demo")
                    .display()
            )
            .as_str()
        ),
        "a forced companion build did not keep its export"
    );
    assert_eq!(
        request.log.as_deref(),
        Some(
            machine
                .settings
                .config
                .data_root
                .join("images/hs-demo-firecracker.log")
                .as_path()
        )
    );
    assert!(request.log.as_ref().is_some_and(|log| log.exists()));

    // Creating a companion joins the session network under its own name.
    machine.prepare_session_mounts("demo", "0123456789abcdef");
    machine.fake.insert_image(&companion_build);
    match machine
        .request(
            3,
            Operation::CreateCompanion {
                session_id: "0123456789abcdef".to_string(),
                project: "demo".to_string(),
                companion,
            },
        )
        .outcome
    {
        Outcome::Created { name, .. } => assert!(name.contains("firecracker")),
        other => panic!("expected Created, got {other:?}"),
    }
    let companion_args = machine
        .fake
        .calls()
        .into_iter()
        .find_map(|call| match call {
            DockerCall::RunDetached { arguments, .. } if arguments.contains(&companion_build) => {
                Some(arguments)
            }
            _ => None,
        })
        .expect("companion run");
    assert_eq!(
        flag_value(&companion_args, "--network").as_deref(),
        Some("agents_0123456789abcdef")
    );
    assert_eq!(
        flag_value(&companion_args, "--network-alias").as_deref(),
        Some("firecracker")
    );
    assert!(
        all_flag_values(&companion_args, "--cap-drop") == ["ALL"],
        "a companion did not drop every capability: {companion_args:?}"
    );
    assert!(
        companion_args
            .windows(2)
            .any(|pair| pair == ["--security-opt", "no-new-privileges"]),
        "a companion did not carry no-new-privileges: {companion_args:?}"
    );
    assert!(
        !companion_args
            .iter()
            .any(|word| word == "--privileged" || word == "--pid=host" || word == "host"),
        "a companion carried a host/privileged switch: {companion_args:?}"
    );
    assert!(
        !all_flag_values(&companion_args, "-v")
            .iter()
            .any(|mount| mount.contains("docker.sock") || mount.contains("secrets")),
        "a companion mounted a forbidden host path: {companion_args:?}"
    );
}

#[test]
fn a_project_build_exports_and_imports_only_its_own_scope() {
    let mut machine = Machine::new("cache-scopes");
    let base = holosmith_broker::images::base_image();
    machine.reconfigure(|settings| settings.config.base_image = base.clone());
    machine.project_with_recipe(
        "demo",
        "ARG HOLOSMITH_BASE_IMAGE\nFROM ${HOLOSMITH_BASE_IMAGE}\n",
    );
    let data = machine.settings.config.data_root.clone();
    let base_scope = data.join("cache/buildkit/base");
    let demo_scope = data.join("cache/buildkit/projects/demo");
    let other_scope = data.join("cache/buildkit/projects/other");
    for scope in [&base_scope, &demo_scope, &other_scope] {
        std::fs::create_dir_all(scope).expect("cache scope");
        std::fs::write(scope.join("index.json"), VALID_INDEX).expect("cache index");
    }
    match machine
        .request(
            1,
            Operation::BuildProjectImage {
                project: "demo".to_string(),
                force: false,
            },
        )
        .outcome
    {
        Outcome::Built { .. } => {}
        other => panic!("expected Built, got {other:?}"),
    }
    let builds = machine.fake.build_requests();
    assert_eq!(
        builds.len(),
        2,
        "expected base and project builds: {builds:?}"
    );
    let base_build = &builds[0];
    assert_eq!(
        base_build.cache_from,
        [format!("type=local,src={}", base_scope.display())]
    );
    assert_eq!(
        base_build.cache_to.as_deref(),
        Some(format!("type=local,dest={},mode=max", base_scope.display()).as_str())
    );
    assert!(!format!("{base_build:?}").contains(&other_scope.display().to_string()));
    let project_build = &builds[1];
    assert_eq!(
        project_build.cache_from,
        [format!("type=local,src={}", demo_scope.display())]
    );
    assert_eq!(
        project_build.cache_to.as_deref(),
        Some(format!("type=local,dest={},mode=max", demo_scope.display()).as_str())
    );
    assert!(!format!("{project_build:?}").contains(&other_scope.display().to_string()));
}

const VALID_INDEX: &str = r#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":[{"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":123}]}"#;

fn seed_cache_dirs(machine: &Machine) {
    let data = &machine.settings.config.data_root;
    for dir in [
        data.join("cache/buildkit/base"),
        data.join("cache/buildkit/projects/demo"),
        data.join("cache/buildkit/projects/other"),
    ] {
        std::fs::create_dir_all(&dir).expect("cache dir");
        std::fs::write(dir.join("index.json"), VALID_INDEX).expect("cache index");
    }
}

fn enable_sysbox(machine: &mut Machine) {
    machine.reconfigure(|settings| {
        settings.runtimes = RuntimeCatalog::default().with("sysbox", "sysbox-runc");
    });
    machine.fake.insert_runtime("sysbox-runc");
}

fn insert_demo_image(machine: &Machine) {
    let root = machine.settings.config.projects_root.join("demo");
    let resolved = holosmith_broker::images::project_image::resolve(
        &root,
        "demo",
        &machine.settings.config.base_image,
    )
    .expect("the fixture recipe resolves");
    machine.fake.insert_image(&resolved.image);
}

#[test]
fn a_sysbox_session_mounts_the_machine_build_cache_read_only_for_base_and_own_project() {
    let mut machine = Machine::new("cache-mounts");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    insert_demo_image(&machine);
    enable_sysbox(&mut machine);
    seed_cache_dirs(&machine);
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    assert!(matches!(
        machine
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let arguments = run_args(&machine.fake, "s_0123456789abcdef");
    let data = machine.settings.config.data_root.clone();
    let session_locks = data
        .join("sessions")
        .join("0123456789abcdef")
        .join("build-cache-locks");
    let base_mount = format!(
        "{}:/var/cache/holosmith/buildkit/base:ro",
        data.join("cache/buildkit/base").display()
    );
    let project_mount = format!(
        "{}:/var/cache/holosmith/buildkit/project:ro",
        data.join("cache/buildkit/projects/demo").display()
    );
    let base_lock = format!(
        "{}:/var/cache/holosmith/buildkit/base/index.json.lock",
        session_locks.join("base.lock").display()
    );
    let project_lock = format!(
        "{}:/var/cache/holosmith/buildkit/project/index.json.lock",
        session_locks.join("project.lock").display()
    );
    let mounts = all_flag_values(&arguments, "-v");
    assert!(mounts.contains(&base_mount), "{mounts:?}");
    assert!(mounts.contains(&project_mount), "{mounts:?}");
    assert!(mounts.contains(&base_lock), "{mounts:?}");
    assert!(mounts.contains(&project_lock), "{mounts:?}");
    assert!(
        mounts
            .iter()
            .all(|mount| !mount.contains("cache/buildkit/projects/other")),
        "another project's cache scope was mounted: {mounts:?}"
    );
    let cache_mounts: Vec<&String> = mounts
        .iter()
        .filter(|mount| mount.contains("cache/buildkit"))
        .collect();
    assert_eq!(cache_mounts.len(), 2, "{mounts:?}");
    assert!(
        cache_mounts.iter().all(|mount| mount.ends_with(":ro")),
        "a build cache content mount was writable: {mounts:?}"
    );
    let lock_mounts: Vec<&String> = mounts
        .iter()
        .filter(|mount| mount.contains("index.json.lock"))
        .collect();
    assert_eq!(lock_mounts.len(), 2, "{mounts:?}");
    assert!(
        lock_mounts.iter().all(|mount| !mount.ends_with(":ro")),
        "a per-session cache lock mount was read-only: {mounts:?}"
    );
    let env = all_flag_values(&arguments, "--env");
    assert!(
        !env.iter()
            .any(|entry| entry.starts_with("HOLOSMITH_BUILD_CACHE=")),
        "the broker exported the build cache variable instead of session-init: {env:?}"
    );

    let standard = Machine::new("cache-mounts-standard");
    standard.project_with_recipe("demo", "FROM holosmith-base:test\n");
    insert_demo_image(&standard);
    seed_cache_dirs(&standard);
    let request = standard.session_request("demo", "0123456789abcdef");
    assert!(matches!(
        standard
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let arguments = run_args(&standard.fake, "s_0123456789abcdef");
    let mounts = all_flag_values(&arguments, "-v");
    assert_eq!(
        mounts.len(),
        6,
        "a standard session gained cache mounts: {mounts:?}"
    );
    assert!(!mounts.iter().any(|mount| mount.contains("cache/buildkit")));

    let mut disabled = Machine::new("cache-mounts-disabled");
    disabled.project_with_recipe("demo", "FROM holosmith-base:test\n");
    insert_demo_image(&disabled);
    enable_sysbox(&mut disabled);
    seed_cache_dirs(&disabled);
    disabled.reconfigure(|settings| settings.config.machine_build_cache_gb = 0);
    let mut request = disabled.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    assert!(matches!(
        disabled
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let arguments = run_args(&disabled.fake, "s_0123456789abcdef");
    assert!(
        !all_flag_values(&arguments, "-v")
            .iter()
            .any(|mount| mount.contains("cache/buildkit")),
        "a disabled cache was still mounted: {arguments:?}"
    );

    let mut absent = Machine::new("cache-mounts-absent");
    absent.project_with_recipe("demo", "FROM holosmith-base:test\n");
    insert_demo_image(&absent);
    enable_sysbox(&mut absent);
    let mut request = absent.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    assert!(matches!(
        absent
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let arguments = run_args(&absent.fake, "s_0123456789abcdef");
    assert!(
        !all_flag_values(&arguments, "-v")
            .iter()
            .any(|mount| mount.contains("cache/buildkit")),
        "an absent cache directory was mounted: {arguments:?}"
    );
}

#[test]
fn mounting_a_project_cache_scope_refreshes_its_last_used_stamp() {
    let mut machine = Machine::new("cache-stamp");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    insert_demo_image(&machine);
    enable_sysbox(&mut machine);
    let scope = machine
        .settings
        .config
        .data_root
        .join("cache/buildkit/projects/demo");
    std::fs::create_dir_all(&scope).expect("project scope");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    std::fs::File::open(&scope)
        .expect("scope opens")
        .set_modified(old)
        .expect("scope mtime is settable");
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    assert!(matches!(
        machine
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let modified = std::fs::metadata(&scope)
        .expect("scope metadata")
        .modified()
        .expect("scope mtime");
    assert!(
        modified > old,
        "mounting the project cache scope did not refresh its last-used stamp"
    );
}

#[test]
fn a_cache_layer_failure_retries_once_without_cache_flags_and_succeeds() {
    let machine = Machine::new("cache-fallback");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    machine.fake.fail_build(
        "ERROR: failed to build: failed to solve: error writing layer blob: rpc error: code = Unknown desc = failed to lock cache store for export: open /cache/cache.lock: permission denied",
    );
    match machine
        .request(
            1,
            Operation::BuildProjectImage {
                project: "demo".to_string(),
                force: false,
            },
        )
        .outcome
    {
        Outcome::Built { images, .. } => assert_eq!(images.len(), 1),
        other => panic!("expected Built after cache fallback, got {other:?}"),
    }
    let builds = machine.fake.build_requests();
    assert_eq!(builds.len(), 2, "expected one cache retry: {builds:?}");
    assert!(
        builds[0].cache_to.is_some(),
        "the first build did not try the cache: {builds:?}"
    );
    assert!(
        builds[1].cache_from.is_empty() && builds[1].cache_to.is_none(),
        "the cache-failure retry still carried cache flags: {builds:?}"
    );
}

#[test]
fn a_recipe_failure_after_a_cache_import_warning_is_not_retried() {
    let machine = Machine::new("cache-no-retry");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    machine.fake.fail_build(
        "WARNING: local cache import at /cache skipped due to err: could not lock /cache/index.json.lock: open /cache/index.json.lock: permission denied\nERROR: process \"/bin/sh -c exit 1\": exit code: 1",
    );
    let (code, _) = machine.refused(Operation::BuildProjectImage {
        project: "demo".to_string(),
        force: false,
    });
    assert_eq!(code, "build_failed");
    assert_eq!(
        machine.fake.build_requests().len(),
        1,
        "a recipe failure after a cache warning was retried: {:?}",
        machine.fake.build_requests()
    );
}

#[test]
fn cache_lock_and_import_failures_retry_once_without_cache_flags() {
    for (label, failure) in [
        (
            "cache-lock-fallback",
            "ERROR: failed to build: failed to solve: could not lock /cache/index.json.lock: open /cache/index.json.lock: permission denied",
        ),
        (
            "cache-import-fallback",
            "ERROR: failed to build: failed to solve: local cache import at /cache skipped due to err: could not lock /cache/index.json.lock: open /cache/index.json.lock: permission denied",
        ),
    ] {
        let machine = Machine::new(label);
        machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
        machine.fake.fail_build(failure);
        match machine
            .request(
                1,
                Operation::BuildProjectImage {
                    project: "demo".to_string(),
                    force: false,
                },
            )
            .outcome
        {
            Outcome::Built { images, .. } => assert_eq!(images.len(), 1),
            other => panic!("expected Built after {label} fallback, got {other:?}"),
        }
        let builds = machine.fake.build_requests();
        assert_eq!(
            builds.len(),
            2,
            "{label}: expected one cache retry: {builds:?}"
        );
        assert!(
            builds[0].cache_to.is_some(),
            "{label}: the first build did not try the cache: {builds:?}"
        );
        assert!(
            builds[1].cache_from.is_empty() && builds[1].cache_to.is_none(),
            "{label}: the cache-failure retry still carried cache flags: {builds:?}"
        );
    }
}

#[test]
fn cache_enforcement_is_skipped_when_the_project_image_already_exists() {
    let machine = Machine::new("cache-gc-skipped");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    insert_demo_image(&machine);
    let data = machine.settings.config.data_root.clone();
    let stale = data.join("cache/buildkit/projects/gone");
    std::fs::create_dir_all(&stale).expect("stale cache scope");
    std::fs::write(stale.join("blob"), vec![0u8; 10]).expect("stale cache blob");
    match machine
        .request(
            1,
            Operation::BuildProjectImage {
                project: "demo".to_string(),
                force: false,
            },
        )
        .outcome
    {
        Outcome::Built { sentence, .. } => {
            assert!(sentence.contains("already there"), "{sentence}");
        }
        other => panic!("expected Built, got {other:?}"),
    }
    assert!(stale.is_dir(), "a skipped build ran cache enforcement");
    assert_eq!(machine.fake.build_requests().len(), 0);
    match machine
        .request(
            2,
            Operation::BuildProjectImage {
                project: "demo".to_string(),
                force: true,
            },
        )
        .outcome
    {
        Outcome::Built { .. } => {}
        other => panic!("expected forced Built, got {other:?}"),
    }
    assert_eq!(machine.fake.build_requests().len(), 1);
    assert!(
        !stale.exists(),
        "a real host build did not run cache enforcement"
    );
}

#[test]
fn list_sweep_inspect_and_exists_work_through_the_fake() {
    let machine = Machine::new("inspect");
    machine.fake.insert_container("s_a", true);
    machine.fake.insert_container("s_b", false);
    machine.fake.insert_network("agents_a", true);
    machine.fake.insert_network("agents_b", true);
    let image = format!("holosmith-base:{}", holosmith_core::VERSION);
    machine.fake.insert_image(&image);
    machine
        .fake
        .set_image_labels(&image, BTreeMap::from([("k".to_string(), "v".to_string())]));
    machine
        .fake
        .set_gateway("bridge", Some("172.17.0.1".to_string()));

    match machine
        .request(
            1,
            Operation::List {
                prefix: "s_a".to_string(),
            },
        )
        .outcome
    {
        Outcome::Names { names } => assert_eq!(names, vec!["s_a".to_string()]),
        other => panic!("expected Names, got {other:?}"),
    }
    match machine
        .request(
            2,
            Operation::Inspect {
                subject: InspectSubject::Container,
                name: "s_a".to_string(),
            },
        )
        .outcome
    {
        Outcome::ContainerState { exists, running } => {
            assert!(exists);
            assert!(running);
        }
        other => panic!("expected ContainerState, got {other:?}"),
    }
    match machine
        .request(
            3,
            Operation::Inspect {
                subject: InspectSubject::ImageLabels,
                name: image.clone(),
            },
        )
        .outcome
    {
        Outcome::Labels { labels } => assert_eq!(labels.get("k").map(String::as_str), Some("v")),
        other => panic!("expected Labels, got {other:?}"),
    }
    match machine
        .request(
            4,
            Operation::Inspect {
                subject: InspectSubject::NetworkGateway,
                name: "bridge".to_string(),
            },
        )
        .outcome
    {
        Outcome::Gateway { address } => assert_eq!(address.as_deref(), Some("172.17.0.1")),
        other => panic!("expected Gateway, got {other:?}"),
    }
    match machine
        .request(
            5,
            Operation::Exists {
                subject: ExistsSubject::Image,
                name: image.clone(),
            },
        )
        .outcome
    {
        Outcome::Exists { exists } => assert!(exists),
        other => panic!("expected Exists, got {other:?}"),
    }
    match machine
        .request(
            6,
            Operation::Exists {
                subject: ExistsSubject::Container,
                name: "s_b".to_string(),
            },
        )
        .outcome
    {
        Outcome::Exists { exists } => assert!(exists),
        other => panic!("expected Exists, got {other:?}"),
    }
    match machine
        .request(
            7,
            Operation::Exists {
                subject: ExistsSubject::ContainerRunning,
                name: "s_b".to_string(),
            },
        )
        .outcome
    {
        Outcome::Exists { exists } => assert!(!exists),
        other => panic!("expected Exists false, got {other:?}"),
    }
    match machine
        .request(
            8,
            Operation::Sweep {
                prefix: "s_".to_string(),
            },
        )
        .outcome
    {
        Outcome::Removed { count } => assert_eq!(count, 2),
        other => panic!("expected Removed, got {other:?}"),
    }
    assert!(!machine.fake.container_exists("s_a"));
    assert!(!machine.fake.container_exists("s_b"));
}

#[test]
fn policy_refuses_unknown_runtimes_devices_and_bad_session_shape() {
    let machine = Machine::new("refusals-shape");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let mut base = machine.session_request("demo", "0123456789abcdef");

    base.runtime = Some("gpu".to_string());
    let (code, sentence) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "unknown_runtime");
    assert!(sentence.contains("gpu"), "{sentence}");

    base.runtime = Some("../runc".to_string());
    let (code, _) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "invalid_runtime");

    base.runtime = None;
    base.devices = vec!["esp32".to_string()];
    let (code, sentence) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "unknown_device");
    assert!(sentence.contains("esp32"), "{sentence}");

    base.devices = vec!["/dev/ttyUSB0".to_string()];
    let (code, _) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "invalid_device");

    // A configured device whose host path is absent falls back to creating without it.
    let missing_device = machine.root.join("missing-device");
    machine.set_project_devices("demo", &[("esp32", DeviceBinding::new(&missing_device))]);
    base.devices = vec!["esp32".to_string()];
    match machine
        .request(
            1,
            Operation::CreateSession {
                session: base.clone(),
            },
        )
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, "s_0123456789abcdef");
            assert_eq!(unattached_devices, ["esp32"]);
        }
        other => panic!("expected Created with unattached devices, got {other:?}"),
    }
    let fallback_args = last_run_args(&machine.fake, "s_0123456789abcdef");
    assert!(
        !fallback_args
            .iter()
            .any(|word| word == "--device" || word == "--group-add"),
        "a fallback container carried a device flag: {fallback_args:?}"
    );
    machine.request(
        2,
        Operation::RemoveSession {
            session_id: "0123456789abcdef".to_string(),
        },
    );

    let present = machine.root.join("device");
    std::fs::write(&present, "").expect("device stand-in");
    machine.set_project_devices(
        "demo",
        &[
            ("esp32", DeviceBinding::new(&present)),
            (
                "other",
                DeviceBinding::new(&present).restricted_to(vec!["elsewhere".to_string()]),
            ),
        ],
    );
    base.devices = vec!["other".to_string()];
    let (code, _) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "device_not_allowed");
    base.devices = vec!["esp32".to_string()];
    assert!(matches!(
        machine
            .request(
                1,
                Operation::CreateSession {
                    session: base.clone()
                }
            )
            .outcome,
        Outcome::Created { .. }
    ));

    base.session_id = "../escape".to_string();
    let (code, _) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "invalid_session");
    base.session_id = "0123456789abcdef".to_string();

    base.project = "../escape".to_string();
    let (code, _) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "invalid_project");
    base.project = "demo".to_string();

    base.model = String::new();
    let (code, _) = machine.refused(Operation::CreateSession {
        session: base.clone(),
    });
    assert_eq!(code, "invalid_model");
    base.model = "claude-sonnet-4.5".to_string();

    base.subagents = true;
    assert!(matches!(
        machine
            .request(
                2,
                Operation::CreateSession {
                    session: base.clone()
                }
            )
            .outcome,
        Outcome::Created { .. }
    ));
    let arguments = run_args(&machine.fake, "s_0123456789abcdef");
    assert!(arguments.iter().any(|word| word == "-e"), "{arguments:?}");
}

#[test]
fn policy_refuses_mounts_outside_the_machine_roots_and_secret_mounts_on_sessions() {
    let machine = Machine::new("refusals-mounts");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let base = machine.session_request("demo", "0123456789abcdef");

    let mut outside = base.clone();
    outside.mounts = vec![MountSpec {
        host: PathBuf::from("/etc/passwd"),
        at: PathBuf::from("/etc/passwd"),
        read_only: true,
        source: MountSource::File,
    }];
    let (code, sentence) = machine.refused(Operation::CreateSession { session: outside });
    assert_eq!(code, "mount_not_allowed");
    assert!(!sentence.contains("docker"), "{sentence}");

    let mut parent = base.clone();
    parent.mounts = vec![MountSpec {
        host: machine.root.join("data/../escape"),
        at: PathBuf::from("/escape"),
        read_only: false,
        source: MountSource::Directory,
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: parent });
    assert_eq!(code, "mount_not_allowed");

    let mut relative = base.clone();
    relative.mounts = vec![MountSpec {
        host: PathBuf::from("relative/mount"),
        at: PathBuf::from("/mnt"),
        read_only: false,
        source: MountSource::Directory,
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: relative });
    assert_eq!(code, "mount_not_allowed");

    let secrets = machine.settings.config.data_root.join("secrets");
    let mut secret = base.clone();
    secret.mounts = vec![MountSpec {
        host: secrets.clone(),
        at: secrets.clone(),
        read_only: true,
        source: MountSource::Directory,
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: secret });
    assert_eq!(code, "secret_mount_forbidden");

    let mut socket = base.clone();
    socket.mounts = vec![MountSpec {
        host: PathBuf::from("/var/run/docker.sock"),
        at: PathBuf::from("/var/run/docker.sock"),
        read_only: false,
        source: MountSource::File,
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: socket });
    assert_eq!(code, "mount_not_allowed");

    // A mount source that does not exist is refused with its own code, not silently created by Docker.
    let missing = machine.root.join("data/sessions/0123456789abcdef/missing");
    let mut absent = base.clone();
    absent.mounts = vec![MountSpec {
        host: missing.clone(),
        at: missing,
        read_only: false,
        source: MountSource::Directory,
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: absent });
    assert_eq!(code, "mount_missing");

    // A companion may not name the secrets directory either.
    let companion =
        machine.project_with_companion("demo", "firecracker", "FROM holosmith-base:test\n");
    let mut bad_companion = companion.clone();
    bad_companion.mounts = vec![MountSpec {
        host: secrets.clone(),
        at: secrets,
        read_only: true,
        source: MountSource::Directory,
    }];
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: bad_companion,
        force: false,
    });
    assert_eq!(code, "secret_mount_forbidden");
}

#[test]
fn configured_host_resources_are_mounted_read_write_and_passed_as_pi_flags() {
    let mut machine = Machine::new("host-resources");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let skills = PathBuf::from("/host/pi-skills");
    let prompts = PathBuf::from("/host/pi-prompts");
    machine.reconfigure(|settings| {
        settings.config.agent.skill_dirs = vec![skills.clone()];
        settings.config.agent.prompt_dirs = vec![prompts.clone()];
    });
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.resources = holosmith_core::container::configured_resources(
        std::slice::from_ref(&skills),
        std::slice::from_ref(&prompts),
    );
    let outcome = machine
        .request(1, Operation::CreateSession { session: request })
        .outcome;
    assert!(matches!(outcome, Outcome::Created { .. }), "{outcome:?}");
    let arguments = run_args(&machine.fake, "s_0123456789abcdef");
    let home = machine
        .settings
        .config
        .data_root
        .join("sessions/0123456789abcdef/pi-home");
    assert_eq!(
        all_flag_values(&arguments, "--mount"),
        [
            format!(
                "type=bind,source={},target={}",
                skills.display(),
                home.join("resources/skills/0").display()
            ),
            format!(
                "type=bind,source={},target={}",
                prompts.display(),
                home.join("resources/prompts/0").display()
            ),
        ]
    );
    assert!(
        !all_flag_values(&arguments, "--mount")
            .iter()
            .any(|mount| mount.contains("readonly")),
        "a session's host resource mount was read-only: {arguments:?}"
    );
    assert_eq!(
        all_flag_values(&arguments, "--skill"),
        [home.join("resources/skills/0").display().to_string()]
    );
    assert_eq!(
        all_flag_values(&arguments, "--prompt-template"),
        [home.join("resources/prompts/0").display().to_string()]
    );
}

#[test]
fn a_session_resource_source_must_be_configured_and_never_secret_or_socket() {
    use holosmith_core::container::{ResourceKind, ResourceSource};

    let mut machine = Machine::new("resource-policy");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let base = machine.session_request("demo", "0123456789abcdef");

    let mut outside = base.clone();
    outside.resources = vec![ResourceSource {
        kind: ResourceKind::Skill,
        index: 0,
        host: PathBuf::from("/host/unconfigured"),
    }];
    let (code, sentence) = machine.refused(Operation::CreateSession { session: outside });
    assert_eq!(code, "mount_not_allowed");
    assert!(sentence.contains("/host/unconfigured"), "{sentence}");

    let secrets = machine.settings.config.data_root.join("secrets");
    machine.reconfigure(|settings| settings.config.agent.skill_dirs = vec![secrets.clone()]);
    let mut secret = machine.session_request("demo", "0123456789abcdef");
    secret.resources = vec![ResourceSource {
        kind: ResourceKind::Skill,
        index: 0,
        host: secrets.clone(),
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: secret });
    assert_eq!(code, "secret_mount_forbidden");

    let socket = machine.settings.docker_socket.clone();
    machine.reconfigure(|settings| settings.config.agent.skill_dirs = vec![socket.clone()]);
    let mut socket_request = machine.session_request("demo", "0123456789abcdef");
    socket_request.resources = vec![ResourceSource {
        kind: ResourceKind::Skill,
        index: 0,
        host: socket,
    }];
    let (code, _) = machine.refused(Operation::CreateSession {
        session: socket_request,
    });
    assert_eq!(code, "mount_not_allowed");
}

#[test]
fn logical_runtime_and_device_catalogues_resolve_host_runtime_groups_and_refusals() {
    let mut machine = Machine::new("catalogues");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let device_path = machine.root.join("fake-device");
    // The path is deliberately absent on the host; the fake Docker adapter's device filesystem says it is there.
    machine.reconfigure(|settings| {
        settings.runtimes = RuntimeCatalog::default().with("sysbox", "sysbox-runc");
    });
    machine.set_project_devices(
        "demo",
        &[
            ("esp32", DeviceBinding::new(&device_path).gid(993)),
            (
                "restricted",
                DeviceBinding::new(&device_path).restricted_to(vec!["elsewhere".to_string()]),
            ),
        ],
    );
    machine.fake.set_device_present(&device_path, true);
    machine.fake.insert_runtime("sysbox-runc");

    // A mapped logical runtime and device become --runtime and --device/--group-add.
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    request.devices = vec!["esp32".to_string()];
    match machine
        .request(
            1,
            Operation::CreateSession {
                session: request.clone(),
            },
        )
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, "s_0123456789abcdef");
            assert!(unattached_devices.is_empty(), "{unattached_devices:?}");
        }
        other => panic!("expected Created, got {other:?}"),
    }
    let args = run_args(&machine.fake, "s_0123456789abcdef");
    assert_eq!(
        flag_value(&args, "--runtime").as_deref(),
        Some("sysbox-runc"),
        "{args:?}"
    );
    assert_eq!(
        all_flag_values(&args, "--device"),
        vec![format!("{0}:{0}", device_path.display())],
        "{args:?}"
    );
    assert_eq!(
        all_flag_values(&args, "--group-add"),
        vec!["993".to_string()],
        "{args:?}"
    );
    machine.request(
        10,
        Operation::RemoveSession {
            session_id: "0123456789abcdef".to_string(),
        },
    );

    // A mapped host runtime the daemon does not offer is refused, and adding it fixes the same request.
    machine.fake.set_runtimes(["runc"]);
    let (code, sentence) = machine.refused(Operation::CreateSession {
        session: request.clone(),
    });
    assert_eq!(code, "runtime_unavailable", "{sentence}");
    assert!(
        sentence.contains("sysbox-runc") && sentence.contains("sysbox"),
        "{sentence}"
    );
    machine.fake.insert_runtime("sysbox-runc");

    // A device the fake filesystem says is absent falls back to creating with no requested devices.
    machine.fake.set_device_present(&device_path, false);
    match machine
        .request(
            11,
            Operation::CreateSession {
                session: request.clone(),
            },
        )
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, "s_0123456789abcdef");
            assert_eq!(unattached_devices, ["esp32"]);
        }
        other => panic!("expected Created with unattached devices, got {other:?}"),
    }
    let fallback_args = last_run_args(&machine.fake, "s_0123456789abcdef");
    assert!(
        all_flag_values(&fallback_args, "--device").is_empty(),
        "{fallback_args:?}"
    );
    assert!(
        all_flag_values(&fallback_args, "--group-add").is_empty(),
        "{fallback_args:?}"
    );
    machine.request(
        12,
        Operation::RemoveSession {
            session_id: "0123456789abcdef".to_string(),
        },
    );
    machine.fake.set_device_present(&device_path, true);

    // Project restriction and unknown logical names are refused with their own codes.
    let mut restricted = request.clone();
    restricted.devices = vec!["restricted".to_string()];
    let (code, sentence) = machine.refused(Operation::CreateSession {
        session: restricted,
    });
    assert_eq!(code, "device_not_allowed", "{sentence}");
    assert!(
        sentence.contains("demo") && sentence.contains("restricted"),
        "{sentence}"
    );

    let mut unknown_runtime = request.clone();
    unknown_runtime.runtime = Some("gpu".to_string());
    let (code, _) = machine.refused(Operation::CreateSession {
        session: unknown_runtime,
    });
    assert_eq!(code, "unknown_runtime");

    // The companion shares the same catalogs and the same resolve/refuse path.
    let mut companion =
        machine.project_with_companion("demo", "fire", "FROM holosmith-base:test\n");
    companion.runtime = Some("sysbox".to_string());
    companion.devices = vec!["esp32".to_string()];
    assert!(matches!(
        machine
            .request(
                2,
                Operation::CreateCompanion {
                    session_id: "0123456789abcdef".to_string(),
                    project: "demo".to_string(),
                    companion: companion.clone(),
                }
            )
            .outcome,
        Outcome::Created { .. }
    ));
    let companion_args = machine
        .fake
        .calls()
        .into_iter()
        .find_map(|call| match call {
            DockerCall::RunDetached { name, arguments } if name.contains("fire") => Some(arguments),
            _ => None,
        })
        .expect("companion container run");
    assert_eq!(
        flag_value(&companion_args, "--runtime").as_deref(),
        Some("sysbox-runc"),
        "{companion_args:?}"
    );
    assert_eq!(
        all_flag_values(&companion_args, "--device"),
        vec![format!("{0}:{0}", device_path.display())],
        "{companion_args:?}"
    );
    assert_eq!(
        all_flag_values(&companion_args, "--group-add"),
        vec!["993".to_string()],
        "{companion_args:?}"
    );

    // The default request still has no --runtime flag: runc is Docker's own default.
    let default_request = machine.session_request("demo", "fedcba9876543210");
    assert!(matches!(
        machine
            .request(
                3,
                Operation::CreateSession {
                    session: default_request
                }
            )
            .outcome,
        Outcome::Created { .. }
    ));
    let default_args = run_args(&machine.fake, "s_fedcba9876543210");
    assert_eq!(
        flag_value(&default_args, "--runtime"),
        None,
        "{default_args:?}"
    );

    // A mapped device is attached at container create, so recreating while the host path is absent creates
    // without it and reports it, and plugging it back in lets the next recreate carry --device/--group-add again.
    let hotplug_id = "0011223344556677";
    let hotplug_name = format!("s_{hotplug_id}");
    let mut hotplug = machine.session_request("demo", hotplug_id);
    hotplug.runtime = Some("sysbox".to_string());
    hotplug.devices = vec!["esp32".to_string()];
    machine.fake.set_device_present(&device_path, false);
    match machine
        .request(
            13,
            Operation::CreateSession {
                session: hotplug.clone(),
            },
        )
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, hotplug_name);
            assert_eq!(unattached_devices, ["esp32"]);
        }
        other => panic!("expected Created with unattached devices, got {other:?}"),
    }
    let absent_args = last_run_args(&machine.fake, &hotplug_name);
    assert!(
        all_flag_values(&absent_args, "--device").is_empty(),
        "{absent_args:?}"
    );
    assert!(
        all_flag_values(&absent_args, "--group-add").is_empty(),
        "{absent_args:?}"
    );
    machine.request(
        14,
        Operation::RemoveSession {
            session_id: hotplug_id.to_string(),
        },
    );
    machine.fake.set_device_present(&device_path, true);
    match machine
        .request(
            15,
            Operation::CreateSession {
                session: hotplug.clone(),
            },
        )
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, hotplug_name);
            assert!(unattached_devices.is_empty(), "{unattached_devices:?}");
        }
        other => panic!("expected Created, got {other:?}"),
    }
    let attached_args = last_run_args(&machine.fake, &hotplug_name);
    assert_eq!(
        all_flag_values(&attached_args, "--device"),
        vec![format!("{0}:{0}", device_path.display())],
        "{attached_args:?}"
    );
    assert_eq!(
        all_flag_values(&attached_args, "--group-add"),
        vec!["993".to_string()],
        "{attached_args:?}"
    );
    assert!(matches!(
        machine
            .request(
                16,
                Operation::StopSession {
                    session_id: hotplug_id.to_string()
                }
            )
            .outcome,
        Outcome::Stopped { .. }
    ));
    assert!(matches!(
        machine
            .request(
                17,
                Operation::RemoveSession {
                    session_id: hotplug_id.to_string()
                }
            )
            .outcome,
        Outcome::Ok
    ));
    machine.fake.set_device_present(&device_path, false);
    match machine
        .request(18, Operation::CreateSession { session: hotplug })
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, hotplug_name);
            assert_eq!(unattached_devices, ["esp32"]);
        }
        other => panic!("expected Created with unattached devices, got {other:?}"),
    }
    machine.fake.set_device_present(&device_path, true);
}

#[test]
fn settings_read_the_machine_runtime_catalogue_from_the_config() {
    let mut config = holosmith_core::config::Config::default();
    config.runtimes.insert(
        holosmith_core::runtime::RuntimeName::parse("sysbox").expect("valid runtime"),
        "sysbox-runc".to_string(),
    );
    let settings = Settings::new(config, std::path::PathBuf::from("/bin/true"));
    assert_eq!(
        settings
            .runtimes
            .resolve(Some("sysbox"))
            .expect("config runtime mapping")
            .host,
        "sysbox-runc"
    );
}

#[test]
fn stopping_and_removing_a_session_stops_and_removes_its_companions() {
    let machine = Machine::new("companion-lifecycle");
    let network = NetworkKind::Session {
        session_id: "0123456789abcdef".to_string(),
    };
    assert!(matches!(
        machine
            .request(1, Operation::EnsureNetwork { network })
            .outcome,
        Outcome::Ok
    ));
    let one = machine.project_with_companion("demo", "db", "FROM holosmith-base:test\n");
    let two = machine.project_with_companion("demo", "cache", "FROM holosmith-base:test\n");
    for (id, companion) in [(2, one), (3, two)] {
        match machine
            .request(
                id,
                Operation::CreateCompanion {
                    session_id: "0123456789abcdef".to_string(),
                    project: "demo".to_string(),
                    companion,
                },
            )
            .outcome
        {
            Outcome::Created { name, .. } => {
                assert!(name.starts_with("c_0123456789abcdef_"), "{name}")
            }
            other => panic!("expected Created, got {other:?}"),
        }
    }
    assert!(
        machine.fake.container_running("c_0123456789abcdef_db")
            && machine.fake.container_running("c_0123456789abcdef_cache"),
        "the companions were not started"
    );
    match machine
        .request(
            4,
            Operation::StopSession {
                session_id: "0123456789abcdef".to_string(),
            },
        )
        .outcome
    {
        Outcome::Stopped { .. } => {}
        other => panic!("expected Stopped, got {other:?}"),
    }
    assert!(
        !machine.fake.container_running("c_0123456789abcdef_db")
            && !machine.fake.container_running("c_0123456789abcdef_cache"),
        "stopping the session left a companion running"
    );
    assert!(
        machine.fake.container_exists("c_0123456789abcdef_db")
            && machine.fake.container_exists("c_0123456789abcdef_cache"),
        "stopping the session removed its companions instead of stopping them"
    );
    assert!(matches!(
        machine
            .request(
                5,
                Operation::RemoveSession {
                    session_id: "0123456789abcdef".to_string(),
                },
            )
            .outcome,
        Outcome::Ok
    ));
    assert!(
        !machine.fake.container_exists("c_0123456789abcdef_db")
            && !machine.fake.container_exists("c_0123456789abcdef_cache"),
        "removing the session left a companion behind"
    );
    // The explicit companion lifecycle requests are the same idempotent operations for a resume/delete path.
    machine.fake.insert_container("c_0123456789abcdef_db", true);
    assert!(matches!(
        machine
            .request(
                6,
                Operation::RemoveCompanions {
                    session_id: "0123456789abcdef".to_string(),
                },
            )
            .outcome,
        Outcome::Ok
    ));
    assert!(!machine.fake.container_exists("c_0123456789abcdef_db"));
    assert!(matches!(
        machine
            .request(
                7,
                Operation::RemoveCompanions {
                    session_id: "0123456789abcdef".to_string(),
                },
            )
            .outcome,
        Outcome::Ok
    ));
}

#[test]
fn companion_cleanup_continues_across_individual_failures_and_reports_them() {
    let machine = Machine::new("companion-best-effort");
    let network = NetworkKind::Session {
        session_id: "0123456789abcdef".to_string(),
    };
    assert!(matches!(
        machine
            .request(1, Operation::EnsureNetwork { network })
            .outcome,
        Outcome::Ok
    ));
    let one = machine.project_with_companion("demo", "a", "FROM holosmith-base:test\n");
    let two = machine.project_with_companion("demo", "b", "FROM holosmith-base:test\n");
    for (id, companion) in [(2, one), (3, two)] {
        assert!(matches!(
            machine
                .request(
                    id,
                    Operation::CreateCompanion {
                        session_id: "0123456789abcdef".to_string(),
                        project: "demo".to_string(),
                        companion,
                    },
                )
                .outcome,
            Outcome::Created { .. }
        ));
    }
    machine.fake.fail_next("the first companion stop failed");
    let (code, sentence) = machine.refused(Operation::StopCompanions {
        session_id: "0123456789abcdef".to_string(),
    });
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(
        sentence.contains("c_0123456789abcdef_a"),
        "the failed companion is not named: {sentence}"
    );
    assert!(
        machine.fake.container_running("c_0123456789abcdef_a"),
        "the first stop was expected to fail"
    );
    assert!(
        !machine.fake.container_running("c_0123456789abcdef_b"),
        "one failed stop skipped the other companion"
    );

    machine.fake.insert_container("c_0123456789abcdef_a", true);
    machine.fake.insert_container("c_0123456789abcdef_b", true);
    machine.fake.fail_next("the first companion remove failed");
    let (code, sentence) = machine.refused(Operation::RemoveCompanions {
        session_id: "0123456789abcdef".to_string(),
    });
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(
        sentence.contains("c_0123456789abcdef_a"),
        "the failed companion is not named: {sentence}"
    );
    assert!(
        machine.fake.container_exists("c_0123456789abcdef_a"),
        "the first removal was expected to fail"
    );
    assert!(
        !machine.fake.container_exists("c_0123456789abcdef_b"),
        "one failed removal skipped the other companion"
    );
}

#[test]
fn stopping_or_removing_a_session_still_touches_its_container_when_companions_fail() {
    let machine = Machine::new("companion-session-best-effort");
    let session = "0123456789abcdef".to_string();
    machine.fake.insert_container("s_0123456789abcdef", true);
    machine.fake.insert_container("c_0123456789abcdef_db", true);
    machine.fake.fail_next("the companion stop refused");
    let (code, sentence) = machine.refused(Operation::StopSession {
        session_id: session.clone(),
    });
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(
        !machine.fake.container_running("s_0123456789abcdef"),
        "a companion stop failure skipped stopping the session container"
    );

    machine.fake.insert_container("s_0123456789abcdef", true);
    machine.fake.insert_container("c_0123456789abcdef_db", true);
    machine.fake.fail_next("the companion remove refused");
    let (code, sentence) = machine.refused(Operation::RemoveSession {
        session_id: session,
    });
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(
        !machine.fake.container_exists("s_0123456789abcdef"),
        "a companion remove failure skipped removing the session container"
    );
}

#[test]
fn a_companion_creation_refusal_rolls_back_its_container_and_keeps_other_sessions_alone() {
    let machine = Machine::new("companion-failure");
    let companion = machine.project_with_companion("demo", "db", "FROM holosmith-base:test\n");
    machine
        .fake
        .fail_next("the daemon refused to run the companion");
    let (code, sentence) = machine.refused(Operation::CreateCompanion {
        session_id: "0123456789abcdef".to_string(),
        project: "demo".to_string(),
        companion: companion.clone(),
    });
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(!machine.fake.container_exists("c_0123456789abcdef_db"));
    // Another session's companion with a similar id is not this session's to remove.
    machine.fake.insert_container("c_fedcba9876543210_db", true);
    assert!(matches!(
        machine
            .request(
                8,
                Operation::RemoveCompanions {
                    session_id: "0123456789abcdef".to_string(),
                },
            )
            .outcome,
        Outcome::Ok
    ));
    assert!(
        machine.fake.container_exists("c_fedcba9876543210_db"),
        "removing one session's companions took another session's"
    );
}

#[test]
fn policy_refuses_bad_recipes_companions_networks_proxies_and_unknown_inspects() {
    let machine = Machine::new("refusals-other");

    machine.project_with_recipe("empty", "  \n");
    let (code, sentence) = machine.refused(Operation::BuildProjectImage {
        project: "empty".to_string(),
        force: false,
    });
    assert_eq!(code, "unusable_image");
    assert!(sentence.contains("empty"), "{sentence}");

    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let companion = machine.project_with_companion("demo", "fire", "FROM holosmith-base:test\n");
    let mut bad_name = companion.clone();
    bad_name.name = "a/b".to_string();
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: bad_name,
        force: false,
    });
    assert_eq!(code, "invalid_companion");
    let mut escape = companion.clone();
    escape.dockerfile = "../outside.Dockerfile".to_string();
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: escape,
        force: false,
    });
    assert_eq!(code, "invalid_companion");

    let (code, _) = machine.refused(Operation::EnsureNetwork {
        network: NetworkKind::Session {
            session_id: "../escape".to_string(),
        },
    });
    assert_eq!(code, "invalid_session");

    let (code, _) = machine.refused(Operation::Inspect {
        subject: InspectSubject::ImageLabels,
        name: "evil:latest".to_string(),
    });
    assert_eq!(code, "unknown_image");
    let (code, _) = machine.refused(Operation::Exists {
        subject: ExistsSubject::Image,
        name: "evil:latest".to_string(),
    });
    assert_eq!(code, "unknown_image");

    let (code, _) = machine.refused(Operation::List {
        prefix: String::new(),
    });
    assert_eq!(code, "invalid_prefix");
    let (code, _) = machine.refused(Operation::Sweep {
        prefix: "../".to_string(),
    });
    assert_eq!(code, "invalid_prefix");

    let (code, _) = machine.refused(Operation::Inspect {
        subject: InspectSubject::Container,
        name: "bad name".to_string(),
    });
    assert_eq!(code, "invalid_name");
}

#[test]
fn docker_failures_become_semantic_refusals_and_never_leak_docker_stderr() {
    let machine = Machine::new("docker-error");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    machine
        .fake
        .fail_next("the daemon exploded: Error response from daemon: secret stderr");
    let request = machine.session_request("demo", "0123456789abcdef");
    let (code, sentence) = machine.refused(Operation::CreateSession { session: request });
    assert_eq!(code, "docker_failed");
    assert!(
        !sentence.contains("secret stderr") && !sentence.contains("Error response"),
        "Docker stderr leaked into a refusal: {sentence}"
    );
    assert!(!sentence.is_empty());
}

#[test]
fn project_image_build_failure_names_the_failing_step_and_the_log() {
    let machine = Machine::new("build-error");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    machine
        .fake
        .fail_build("RUN the failing step printed this line");
    let (code, sentence) = machine.refused(Operation::BuildProjectImage {
        project: "demo".to_string(),
        force: false,
    });
    assert_eq!(code, "build_failed");
    assert!(
        sentence.contains("hs-demo.log"),
        "the refusal does not name the build log: {sentence}"
    );
    assert!(
        sentence.contains("the failing step printed this line"),
        "the refusal does not carry the failing line: {sentence}"
    );
}

#[test]
fn policy_refuses_bad_thinking_helper_duplicate_devices_prefix_and_names() {
    let machine = Machine::new("refusals-more");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let base = machine.session_request("demo", "0123456789abcdef");

    let mut bad = base.clone();
    bad.thinking = "  ".to_string();
    let (code, _) = machine.refused(Operation::CreateSession { session: bad });
    assert_eq!(code, "invalid_thinking");

    let mut bad = base.clone();
    bad.helper = machine.root.join("not-the-helper");
    let (code, _) = machine.refused(Operation::CreateSession { session: bad });
    assert_eq!(code, "invalid_helper");

    let present = machine.root.join("device");
    std::fs::write(&present, "").expect("device stand-in");
    machine.set_project_devices(
        "demo",
        &[
            ("esp32", DeviceBinding::new(&present)),
            ("other", DeviceBinding::new(&present)),
        ],
    );
    let mut duplicate = machine.session_request("demo", "0123456789abcdef");
    duplicate.devices = vec!["esp32".to_string(), "esp32".to_string()];
    let (code, sentence) = machine.refused(Operation::CreateSession { session: duplicate });
    assert_eq!(code, "invalid_device");
    assert!(sentence.contains("esp32"), "{sentence}");

    for prefix in ["", ".", "..", "-x", "a b"] {
        let (code, _) = machine.refused(Operation::List {
            prefix: prefix.to_string(),
        });
        assert_eq!(code, "invalid_prefix", "prefix {prefix:?}");
    }
    for name in ["-x", ".", "..", "bad name"] {
        let (code, _) = machine.refused(Operation::Inspect {
            subject: InspectSubject::Container,
            name: name.to_string(),
        });
        assert_eq!(code, "invalid_name", "name {name:?}");
    }
}

#[test]
fn policy_refuses_companion_runtime_device_and_outside_mounts() {
    let machine = Machine::new("refusals-companion");
    let companion = machine.project_with_companion("demo", "fire", "FROM holosmith-base:test\n");
    // A valid companion is accepted when checked through a build.
    assert!(matches!(
        machine
            .request(
                1,
                Operation::BuildCompanionImage {
                    project: "demo".to_string(),
                    companion: companion.clone(),
                    force: false,
                }
            )
            .outcome,
        Outcome::Built { .. }
    ));
    let mut bad = companion.clone();
    bad.runtime = Some("gpu".to_string());
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: bad,
        force: false,
    });
    assert_eq!(code, "unknown_runtime");

    let mut bad = companion.clone();
    bad.runtime = Some("../runc".to_string());
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: bad,
        force: false,
    });
    assert_eq!(code, "invalid_runtime");

    let mut bad = companion.clone();
    bad.devices = vec!["nope".to_string()];
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: bad,
        force: false,
    });
    assert_eq!(code, "unknown_device");

    let mut bad = companion.clone();
    bad.devices = vec!["/dev/null".to_string()];
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: bad,
        force: false,
    });
    assert_eq!(code, "invalid_device");

    let mut bad = companion.clone();
    bad.mounts = vec![MountSpec {
        host: PathBuf::from("/etc/passwd"),
        at: PathBuf::from("/etc/passwd"),
        read_only: true,
        source: MountSource::File,
    }];
    let (code, _) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: bad,
        force: false,
    });
    assert_eq!(code, "mount_not_allowed");
}

#[test]
fn a_symlink_under_an_allowed_root_cannot_escape_the_mount_whitelist() {
    let machine = Machine::new("symlink-mount");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let base = machine.session_request("demo", "0123456789abcdef");
    let link = machine.settings.config.data_root.join("escape-link");
    std::os::unix::fs::symlink("/etc", &link).expect("symlink");
    let mut request = base;
    request.mounts = vec![MountSpec {
        host: link.clone(),
        at: PathBuf::from("/escape"),
        read_only: true,
        source: MountSource::Directory,
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: request });
    assert_eq!(code, "mount_not_allowed");
}

#[test]
fn image_builds_check_the_daemon_architecture_against_the_compiled_target() {
    let machine = Machine::new("architecture");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let companion = machine.project_with_companion("demo", "fire", "FROM holosmith-base:test\n");
    let target = env!("HOLOSMITH_TARGET");
    let binary = target.split('-').next().unwrap_or(target);
    let expected = match binary {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    let mismatch = if expected == "amd64" {
        "arm64"
    } else {
        "amd64"
    };
    machine.fake.set_arch(mismatch);
    for operation in [
        Operation::SessionImage {
            project: "demo".to_string(),
        },
        Operation::BuildProjectImage {
            project: "demo".to_string(),
            force: true,
        },
        Operation::BuildCompanionImage {
            project: "demo".to_string(),
            companion: companion.clone(),
            force: true,
        },
    ] {
        let (code, sentence) = machine.refused(operation);
        assert_eq!(code, "architecture_mismatch", "{sentence}");
        assert!(sentence.contains(mismatch), "{sentence}");
        assert!(sentence.contains(binary), "{sentence}");
    }
    machine.fake.set_arch("riscv64");
    let (code, sentence) = machine.refused(Operation::SessionImage {
        project: "demo".to_string(),
    });
    assert_eq!(code, "architecture_mismatch");
    assert!(
        sentence.contains("riscv64") && sentence.contains(binary),
        "{sentence}"
    );
}

#[test]
fn sibling_artifact_resolution_never_returns_the_broker_and_the_base_build_archives_the_product_binary()
 {
    let machine = Machine::new("artifacts");
    let release = machine.root.join("release");
    std::fs::create_dir_all(&release).expect("release dir");
    let broker = release.join("holosmith-broker");
    let holosmith = release.join("holosmith");
    std::fs::write(&broker, "BROKER").expect("broker");
    std::fs::write(&holosmith, "HOLOSMITH-PRODUCT").expect("holosmith");
    assert_eq!(
        holosmith_broker::settings::sibling_artifact(&broker, "holosmith").expect("sibling"),
        holosmith
    );
    let empty = machine.root.join("empty/release");
    std::fs::create_dir_all(&empty).expect("empty release dir");
    let missing = empty.join("holosmith-broker");
    assert!(
        holosmith_broker::settings::sibling_artifact(&missing, "holosmith").is_err(),
        "a missing sibling is a refusal, not the broker path"
    );
    assert!(
        holosmith_broker::settings::resolve_artifact(
            &broker,
            Some(broker.clone()),
            "--helper",
            "holosmith"
        )
        .is_err(),
        "the broker binary itself was accepted as a session helper"
    );
    assert_eq!(
        holosmith_broker::settings::resolve_artifact(
            &broker,
            Some(holosmith.clone()),
            "--helper",
            "holosmith"
        )
        .expect("an explicit artifact is accepted"),
        holosmith
    );

    let mut machine = machine;
    let product = machine.root.join("product-holosmith");
    std::fs::write(&product, "PRODUCT-ONLY-BYTES").expect("product binary");
    machine.reconfigure(|settings| {
        settings.product_binary = product.clone();
        settings.config.base_image = holosmith_core::version::base_image();
    });
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    // Helper and product are distinct artifacts; a session mounts the helper, the lazy base build archives the product.
    let request = machine.session_request("demo", "0123456789abcdef");
    assert!(matches!(
        machine
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let args = run_args(&machine.fake, "s_0123456789abcdef");
    let mounts = all_flag_values(&args, "-v");
    assert!(
        mounts
            .iter()
            .any(|mount| mount.contains(&machine.settings.helper.display().to_string())),
        "the session does not mount the helper: {mounts:?}"
    );
    assert!(
        mounts
            .iter()
            .all(|mount| !mount.contains("product-holosmith")),
        "the session mounted the product binary: {mounts:?}"
    );
    let bytes = machine
        .fake
        .build_requests()
        .into_iter()
        .find_map(|build| match build.source {
            BuildSource::Archive(bytes) => Some(bytes),
            BuildSource::Directory { .. } => None,
        })
        .expect("the lazy base build archives the Dockerfile and the product binary");
    assert!(
        bytes
            .windows(b"PRODUCT-ONLY-BYTES".len())
            .any(|window| window == b"PRODUCT-ONLY-BYTES"),
        "the base build did not archive the product binary"
    );
    assert!(
        !bytes
            .windows(b"exit 0".len())
            .any(|window| window == b"exit 0"),
        "the base build archived the helper instead"
    );
}

#[test]
fn broker_socket_preparation_refuses_non_sockets_and_live_sockets_and_sets_modes() {
    let root = std::env::temp_dir().join(format!("hsb-sock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch");
    let run = root.join("run");
    let path = run.join("broker.sock");

    // A regular file is not ours to remove.
    std::fs::create_dir_all(&run).expect("run dir");
    std::fs::write(&path, "operator file").expect("file");
    assert!(holosmith_broker::server::listen(&path).is_err());
    assert!(path.is_file(), "a non-socket was removed");
    std::fs::remove_file(&path).expect("remove file");

    // A live socket is refused, not unlinked.
    let live = std::os::unix::net::UnixListener::bind(&path).expect("live bind");
    assert!(holosmith_broker::server::listen(&path).is_err());
    drop(live);
    assert!(path.exists(), "a live socket was removed");

    // A stale socket is replaced; the new directory is 0700 and socket 0600.
    std::fs::remove_dir_all(&run).expect("remove run");
    let listener = holosmith_broker::server::listen(&path).expect("bind");
    use std::os::unix::fs::PermissionsExt as _;
    assert_eq!(
        std::fs::metadata(&run)
            .expect("run metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(&path)
            .expect("socket metadata")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    drop(listener);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn session_image_builds_probes_and_reports_the_two_launch_facts() {
    let machine = Machine::new("session-image");
    machine.project_with_recipe(
        "demo",
        "ARG HOLOSMITH_BASE_IMAGE\nFROM ${HOLOSMITH_BASE_IMAGE}\n",
    );
    match machine
        .request(
            1,
            Operation::SessionImage {
                project: "demo".to_string(),
            },
        )
        .outcome
    {
        Outcome::SessionImage {
            image,
            pi_version,
            subagents,
        } => {
            assert!(image.starts_with("hs-demo:"), "{image}");
            assert_eq!(pi_version, holosmith_core::pins::pi_version());
            assert!(subagents);
        }
        other => panic!("expected SessionImage, got {other:?}"),
    }
    let probes = machine.fake.image_probe_calls();
    assert_eq!(
        probes, 2,
        "the first resolution probes pi and subagents once"
    );
    match machine
        .request(
            2,
            Operation::SessionImage {
                project: "demo".to_string(),
            },
        )
        .outcome
    {
        Outcome::SessionImage { image, .. } => assert!(image.starts_with("hs-demo:"), "{image}"),
        other => panic!("expected SessionImage, got {other:?}"),
    }
    assert_eq!(
        machine.fake.image_probe_calls(),
        probes,
        "a second start re-probed the image's launch facts"
    );
}

#[test]
fn self_test_runs_on_the_fake_and_cleans_its_network() {
    let machine = Machine::new("selftest");
    match machine.request(1, Operation::SelfTest).outcome {
        Outcome::SelfTest {
            result: holosmith_core::broker_protocol::SelfTestOutcome::Passed,
            ..
        } => {}
        other => panic!("expected Passed self-test, got {other:?}"),
    }
    assert!(!machine.fake.network_exists("holosmith-selftest"));
}

#[test]
fn a_sysbox_session_runs_session_init_mounts_docker_storage_and_keeps_privileged_false() {
    let mut machine = Machine::new("sysbox-session");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    machine.reconfigure(|settings| {
        settings.runtimes = RuntimeCatalog::default().with("sysbox", "sysbox-runc");
    });
    machine.fake.insert_runtime("sysbox-runc");
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    assert!(matches!(
        machine
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let arguments = run_args(&machine.fake, "s_0123456789abcdef");
    assert_eq!(
        flag_value(&arguments, "--runtime").as_deref(),
        Some("sysbox-runc")
    );
    assert_eq!(flag_value(&arguments, "--user").as_deref(), Some("0:0"));
    assert!(!arguments.iter().any(|word| word == "--privileged"));
    let docker = machine
        .settings
        .config
        .data_root
        .join("sessions/0123456789abcdef/docker");
    assert!(
        docker.is_dir(),
        "the session Docker storage was not created"
    );
    assert!(
        all_flag_values(&arguments, "-v")
            .iter()
            .any(|mount| mount == &format!("{}:/var/lib/docker", docker.display())),
        "the inner Docker storage is not mounted: {arguments:?}"
    );
    let image_at = arguments
        .iter()
        .position(|word| word == "hs-demo:" || word.starts_with("hs-demo:"))
        .expect("project image");
    let command = &arguments[image_at + 1..];
    assert_eq!(command[1], "session-init");
    assert_eq!(command[2], "--");
    assert_eq!(command[4], "pty");
    assert_eq!(command[5], "--protocol");
}

#[test]
fn session_storage_cleanup_uses_a_trusted_helper_and_policy_refuses_unsafe_paths() {
    let mut machine = Machine::new("sysbox-cleanup");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    machine.reconfigure(|settings| {
        settings.runtimes = RuntimeCatalog::default().with("sysbox", "sysbox-runc");
    });
    machine.fake.insert_runtime("sysbox-runc");
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    assert!(matches!(
        machine
            .request(1, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    let data_root = machine.settings.config.data_root.clone();
    let session_dir = data_root.join("sessions/0123456789abcdef");
    assert!(session_dir.join("docker").is_dir());

    machine.fake.clear_calls();
    assert_eq!(
        machine
            .request(
                2,
                Operation::RemoveSessionStorage {
                    session_id: "0123456789abcdef".to_string(),
                }
            )
            .outcome,
        Outcome::Ok
    );
    let cleanup = machine
        .fake
        .calls()
        .into_iter()
        .find_map(|call| match call {
            DockerCall::RunEphemeral { arguments } => Some(arguments),
            _ => None,
        })
        .expect("cleanup ran a trusted helper container");
    let joined = cleanup.join(" ");
    assert!(joined.contains("--network none"), "{joined}");
    assert!(joined.contains("--user 0:0"), "{joined}");
    assert!(joined.contains("--cap-drop ALL"), "{joined}");
    assert!(joined.contains("--cap-add DAC_OVERRIDE"), "{joined}");
    assert!(
        joined.contains("--security-opt no-new-privileges"),
        "{joined}"
    );
    assert!(joined.contains("--entrypoint rm"), "{joined}");
    assert!(
        joined.contains(&format!("-v {}:/cleanup", session_dir.display())),
        "{joined}"
    );
    assert!(
        joined.contains("holosmith-base:test -rf /cleanup/docker"),
        "{joined}"
    );
    assert!(!joined.contains("--privileged"), "{joined}");

    machine.fake.clear_calls();
    let (code, sentence) = machine.refused(Operation::RemoveSessionStorage {
        session_id: "../escape".to_string(),
    });
    assert_eq!(code, "invalid_session");
    assert!(sentence.contains("safe session id"), "{sentence}");
    assert!(
        machine.fake.calls().is_empty(),
        "an invalid session id ran a helper: {:?}",
        machine.fake.calls()
    );

    let outside = machine.root.join("outside-docker");
    std::fs::create_dir_all(&outside).expect("outside dir");
    let escaped_id = "fedcba9876543210";
    let escaped_session = data_root.join("sessions").join(escaped_id);
    std::fs::create_dir_all(&escaped_session).expect("session dir");
    std::os::unix::fs::symlink(&outside, escaped_session.join("docker")).expect("symlink");
    machine.fake.clear_calls();
    let (code, sentence) = machine.refused(Operation::RemoveSessionStorage {
        session_id: escaped_id.to_string(),
    });
    assert_eq!(code, "storage_not_allowed");
    assert!(sentence.contains("symlink"), "{sentence}");
    assert!(
        machine.fake.calls().is_empty(),
        "a symlinked storage path ran a helper: {:?}",
        machine.fake.calls()
    );

    machine.fake.clear_calls();
    assert_eq!(
        machine
            .request(
                3,
                Operation::RemoveSessionStorage {
                    session_id: "1111111111111111".to_string(),
                }
            )
            .outcome,
        Outcome::Ok
    );
    assert!(
        machine.fake.calls().is_empty(),
        "an absent Docker directory started a helper: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn session_storage_measurement_uses_a_trusted_read_only_helper_and_refuses_unsafe_paths() {
    let machine = Machine::new("sysbox-measure");
    let data_root = machine.settings.config.data_root.clone();
    let id = "0123456789abcdef";
    let session_dir = data_root.join("sessions").join(id);
    let docker = session_dir.join("docker");
    std::fs::create_dir_all(&docker).expect("docker dir");
    machine.fake.set_ephemeral_output("12345\t/measure\n");

    assert_eq!(
        machine
            .request(
                1,
                Operation::MeasureSessionStorage {
                    session_id: id.to_string(),
                }
            )
            .outcome,
        Outcome::StorageSize { kib: 12345 }
    );
    let measurement = machine
        .fake
        .calls()
        .into_iter()
        .find_map(|call| match call {
            DockerCall::RunEphemeral { arguments } => Some(arguments),
            _ => None,
        })
        .expect("measurement ran a trusted helper container");
    let joined = measurement.join(" ");
    assert!(joined.contains("--network none"), "{joined}");
    assert!(joined.contains("--user 0:0"), "{joined}");
    assert!(joined.contains("--cap-drop ALL"), "{joined}");
    assert!(joined.contains("--cap-add DAC_OVERRIDE"), "{joined}");
    assert!(
        joined.contains("--security-opt no-new-privileges"),
        "{joined}"
    );
    assert!(joined.contains("--entrypoint du"), "{joined}");
    assert!(
        joined.contains(&format!("-v {}:/measure:ro", docker.display())),
        "{joined}"
    );
    assert!(
        joined.ends_with("holosmith-base:test -sk /measure"),
        "{joined}"
    );
    assert!(!joined.contains("--privileged"), "{joined}");
    assert!(!joined.contains("docker.sock"), "{joined}");

    machine.fake.clear_calls();
    assert_eq!(
        machine
            .request(
                2,
                Operation::MeasureSessionStorage {
                    session_id: "1111111111111111".to_string(),
                }
            )
            .outcome,
        Outcome::StorageSize { kib: 0 }
    );
    assert!(
        machine.fake.calls().is_empty(),
        "an absent Docker directory started a helper: {:?}",
        machine.fake.calls()
    );

    machine.fake.clear_calls();
    let (code, sentence) = machine.refused(Operation::MeasureSessionStorage {
        session_id: "../escape".to_string(),
    });
    assert_eq!(code, "invalid_session");
    assert!(sentence.contains("safe session id"), "{sentence}");
    assert!(
        machine.fake.calls().is_empty(),
        "an invalid session id ran a helper: {:?}",
        machine.fake.calls()
    );

    let outside = machine.root.join("outside-docker");
    std::fs::create_dir_all(&outside).expect("outside dir");
    let escaped_id = "fedcba9876543210";
    let escaped_session = data_root.join("sessions").join(escaped_id);
    std::fs::create_dir_all(&escaped_session).expect("session dir");
    std::os::unix::fs::symlink(&outside, escaped_session.join("docker")).expect("symlink");
    machine.fake.clear_calls();
    let (code, sentence) = machine.refused(Operation::MeasureSessionStorage {
        session_id: escaped_id.to_string(),
    });
    assert_eq!(code, "storage_not_allowed");
    assert!(sentence.contains("symlink"), "{sentence}");
    assert!(
        machine.fake.calls().is_empty(),
        "a symlinked storage path ran a helper: {:?}",
        machine.fake.calls()
    );

    machine.fake.clear_calls();
    machine.fake.fail_next("daemon said a secret");
    let (code, sentence) = machine.refused(Operation::MeasureSessionStorage {
        session_id: id.to_string(),
    });
    assert_eq!(code, "docker_failed");
    assert!(
        !sentence.contains("secret"),
        "Docker's words leaked into the refusal: {sentence}"
    );

    machine.fake.clear_calls();
    machine.fake.set_ephemeral_output("not a count\n");
    let (code, sentence) = machine.refused(Operation::MeasureSessionStorage {
        session_id: id.to_string(),
    });
    assert_eq!(code, "storage_measure_failed");
    assert!(
        sentence.contains("du -sk"),
        "the refusal does not name the expected count: {sentence}"
    );
}

#[test]
fn worktree_ownership_adoption_uses_a_fixed_minimal_helper_and_refuses_unsafe_paths() {
    let machine = Machine::new("worktree-owner");
    let projects = machine.settings.config.projects_root.clone();
    let id = "0123456789abcdef";
    let worktree = projects.join(".worktrees").join(id);
    std::fs::create_dir_all(worktree.join("nested")).expect("worktree");
    std::fs::write(worktree.join("nested/file"), "work\n").expect("file");
    let metadata = std::fs::symlink_metadata(&worktree).expect("metadata");
    use std::os::unix::fs::MetadataExt as _;
    let (uid, gid) = (metadata.uid(), metadata.gid());

    // A different target owner forces the helper to run (the fake Docker does not chown).
    let target_uid = uid.wrapping_add(1);
    let target_gid = gid.wrapping_add(1);
    assert_eq!(
        machine
            .request(
                1,
                Operation::AdoptWorktree {
                    session_id: id.to_string(),
                    project: "demo".to_string(),
                    owner_uid: target_uid,
                    owner_gid: target_gid,
                }
            )
            .outcome,
        Outcome::Ok
    );
    let helper = machine
        .fake
        .calls()
        .into_iter()
        .find_map(|call| match call {
            DockerCall::RunEphemeral { arguments } => Some(arguments),
            _ => None,
        })
        .expect("ownership helper ran");
    let joined = helper.join(" ");
    assert!(joined.contains("--rm"), "{joined}");
    assert!(joined.contains("--network none"), "{joined}");
    assert!(joined.contains("--user 0:0"), "{joined}");
    assert!(joined.contains("--cap-drop ALL"), "{joined}");
    assert!(joined.contains("--cap-add CHOWN"), "{joined}");
    assert!(joined.contains("--cap-add DAC_OVERRIDE"), "{joined}");
    assert!(
        joined.contains("--security-opt no-new-privileges"),
        "{joined}"
    );
    assert!(joined.contains("--entrypoint chown"), "{joined}");
    let mounts: Vec<&String> = helper
        .windows(2)
        .filter(|pair| pair[0] == "-v")
        .map(|pair| &pair[1])
        .collect();
    assert_eq!(
        mounts,
        [&format!("{}:/work", worktree.display())],
        "the ownership helper mounted something besides the session worktree: {helper:?}"
    );
    assert!(
        joined.ends_with(&format!(
            "holosmith-base:test -R -h {target_uid}:{target_gid} /work"
        )),
        "{joined}"
    );
    assert!(!joined.contains("--privileged"), "{joined}");
    assert!(!joined.contains("docker.sock"), "{joined}");

    // Adopting an already host-owned tree is idempotent: no helper runs for the repeated request.
    machine.fake.clear_calls();
    assert_eq!(
        machine
            .request(
                2,
                Operation::AdoptWorktree {
                    session_id: id.to_string(),
                    project: "demo".to_string(),
                    owner_uid: uid,
                    owner_gid: gid,
                }
            )
            .outcome,
        Outcome::Ok
    );
    assert!(
        machine.fake.calls().is_empty(),
        "an already host-owned worktree started a helper: {:?}",
        machine.fake.calls()
    );
    // The port's ensure_owned form is the same idempotent adoption and also skips the helper.
    machine.fake.clear_calls();
    let ownership = holosmith_broker::worktree_owner::DockerWorktreeOwnership::new(
        &machine.fake,
        "holosmith-base:test",
    );
    let changed = holosmith_broker::worktree_owner::WorktreeOwnership::ensure_owned(
        &ownership, &worktree, uid, gid,
    )
    .expect("ensure_owned on an owned tree");
    assert!(changed.is_empty());
    assert!(
        machine.fake.calls().is_empty(),
        "an already host-owned worktree started a helper: {:?}",
        machine.fake.calls()
    );
    // The adopt spelling returns nothing to change for an owned tree too.
    let changed =
        holosmith_broker::worktree_owner::WorktreeOwnership::adopt(&ownership, &worktree, uid, gid)
            .expect("adopt on an owned tree");
    assert!(changed.is_empty());
    assert!(machine.fake.calls().is_empty());

    // An absent worktree is a no-op (delete retry / stop after removal).
    assert_eq!(
        machine
            .request(
                3,
                Operation::AdoptWorktree {
                    session_id: "1111111111111111".to_string(),
                    project: "demo".to_string(),
                    owner_uid: uid,
                    owner_gid: gid,
                }
            )
            .outcome,
        Outcome::Ok
    );
    assert!(machine.fake.calls().is_empty());

    // A symlinked worktree is refused and never mounted.
    let outside = machine.root.join("outside-tree");
    std::fs::create_dir_all(&outside).expect("outside");
    let linked_id = "fedcba9876543210";
    std::fs::create_dir_all(projects.join(".worktrees")).expect("worktrees");
    std::os::unix::fs::symlink(&outside, projects.join(".worktrees").join(linked_id))
        .expect("symlink");
    machine.fake.clear_calls();
    let (code, sentence) = machine.refused(Operation::AdoptWorktree {
        session_id: linked_id.to_string(),
        project: "demo".to_string(),
        owner_uid: uid,
        owner_gid: gid,
    });
    assert_eq!(code, "worktree_not_allowed");
    assert!(sentence.contains("symlink"), "{sentence}");
    assert!(machine.fake.calls().is_empty());

    // A worktree path that is a regular file is refused and never mounted.
    let file_id = "0011223344556677";
    std::fs::write(projects.join(".worktrees").join(file_id), "not a directory")
        .expect("file worktree");
    machine.fake.clear_calls();
    let (code, sentence) = machine.refused(Operation::AdoptWorktree {
        session_id: file_id.to_string(),
        project: "demo".to_string(),
        owner_uid: uid,
        owner_gid: gid,
    });
    assert_eq!(code, "worktree_not_allowed");
    assert!(sentence.contains("not a directory"), "{sentence}");
    assert!(machine.fake.calls().is_empty());

    // Bad session / project ids are refused before any path is composed.
    machine.fake.clear_calls();
    let (code, _) = machine.refused(Operation::AdoptWorktree {
        session_id: "../escape".to_string(),
        project: "demo".to_string(),
        owner_uid: uid,
        owner_gid: gid,
    });
    assert_eq!(code, "invalid_session");
    let (code, _) = machine.refused(Operation::AdoptWorktree {
        session_id: id.to_string(),
        project: "../demo".to_string(),
        owner_uid: uid,
        owner_gid: gid,
    });
    assert_eq!(code, "invalid_project");
    assert!(machine.fake.calls().is_empty());
}

#[test]
fn worktree_policy_refuses_a_symlinked_worktrees_directory_and_never_mounts_outside() {
    let machine = Machine::new("worktree-root-link");
    let projects = machine.settings.config.projects_root.clone();
    let outside = machine.root.join("outside-worktrees");
    let id = "0123456789abcdef";
    std::fs::create_dir_all(outside.join(id)).expect("outside worktree");
    std::os::unix::fs::symlink(&outside, projects.join(".worktrees")).expect("worktrees link");
    let metadata = std::fs::symlink_metadata(outside.join(id)).expect("metadata");
    use std::os::unix::fs::MetadataExt as _;
    let (uid, gid) = (metadata.uid(), metadata.gid());
    let (code, sentence) = machine.refused(Operation::AdoptWorktree {
        session_id: id.to_string(),
        project: "demo".to_string(),
        owner_uid: uid,
        owner_gid: gid,
    });
    assert_eq!(code, "worktree_not_allowed");
    assert!(sentence.contains("symlink"), "{sentence}");
    assert!(
        machine.fake.calls().is_empty(),
        "a symlinked worktrees directory started a helper: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn inner_docker_storage_persists_across_stop_and_container_replacement() {
    let mut machine = Machine::new("storage-persists");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    machine.reconfigure(|settings| {
        settings.runtimes = RuntimeCatalog::default().with("sysbox", "sysbox-runc");
    });
    machine.fake.insert_runtime("sysbox-runc");
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.runtime = Some("sysbox".to_string());
    assert!(matches!(
        machine
            .request(
                1,
                Operation::CreateSession {
                    session: request.clone(),
                }
            )
            .outcome,
        Outcome::Created { .. }
    ));
    let docker = machine
        .settings
        .config
        .data_root
        .join("sessions/0123456789abcdef/docker");
    let marker = docker.join("layer-marker");
    std::fs::write(&marker, "persisted\n").expect("storage marker");

    assert!(matches!(
        machine
            .request(
                2,
                Operation::StopSession {
                    session_id: "0123456789abcdef".to_string(),
                }
            )
            .outcome,
        Outcome::Stopped { .. }
    ));
    assert!(marker.exists(), "stopping removed the inner Docker storage");

    // A resume replaces the container: the old one is removed and a new one created over the same storage.
    assert_eq!(
        machine
            .request(
                3,
                Operation::RemoveSession {
                    session_id: "0123456789abcdef".to_string(),
                }
            )
            .outcome,
        Outcome::Ok
    );
    assert!(matches!(
        machine
            .request(4, Operation::CreateSession { session: request })
            .outcome,
        Outcome::Created { .. }
    ));
    assert!(
        marker.exists(),
        "replacing the session container removed the inner Docker storage"
    );
}

#[test]
fn launch_updater_composes_the_fixed_ephemeral_container_and_creates_the_update_directory() {
    let machine = Machine::new("updater-launch");
    let reply = machine.request(1, Operation::LaunchUpdater);
    assert_eq!(
        reply,
        Reply {
            id: 1,
            outcome: Outcome::Started {
                name: UPDATER_CONTAINER_NAME.to_string(),
            },
        }
    );
    let update_dir = machine.settings.config.data_root.join("update");
    assert!(update_dir.is_dir(), "the update directory was not created");
    let calls = machine.fake.calls();
    let detached: Vec<Vec<String>> = calls
        .iter()
        .filter_map(|call| match call {
            DockerCall::RunDetached { name, arguments } if name == UPDATER_CONTAINER_NAME => {
                Some(arguments.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(detached.len(), 1, "{calls:?}");
    let (uid, gid) =
        holosmith_core::container::owner_of(&machine.settings.config.data_root).expect("owner");
    let deployment = machine
        .settings
        .update
        .as_ref()
        .expect("update environment")
        .deployment_root
        .clone();
    let home = machine
        .settings
        .update
        .as_ref()
        .expect("update environment")
        .home
        .clone();
    assert_eq!(
        detached[0],
        vec![
            "run".to_string(),
            "--rm".to_string(),
            "--detach".to_string(),
            "--name".to_string(),
            "holosmith-updater".to_string(),
            "--network".to_string(),
            "host".to_string(),
            "--cap-drop".to_string(),
            "ALL".to_string(),
            "--security-opt".to_string(),
            "no-new-privileges".to_string(),
            "--user".to_string(),
            format!("{uid}:{gid}"),
            "-v".to_string(),
            "/var/run/docker.sock:/var/run/docker.sock".to_string(),
            "-v".to_string(),
            format!("{}:/deploy:ro", deployment.display()),
            "-v".to_string(),
            format!("{}:/var/lib/holosmith/data/update", update_dir.display()),
            "-v".to_string(),
            "/var/lib/holosmith/config.toml:/var/lib/holosmith/config.toml:ro".to_string(),
            "--env".to_string(),
            format!("HOME={}", home.display()),
            "--env".to_string(),
            format!("PWD={}", deployment.display()),
            "holosmith-updater:local".to_string(),
            "--apply".to_string(),
            "--config".to_string(),
            "/var/lib/holosmith/config.toml".to_string(),
        ]
    );
}

#[test]
fn launch_updater_refuses_while_the_container_exists() {
    let machine = Machine::new("updater-running");
    for running in [true, false] {
        machine
            .fake
            .insert_container(UPDATER_CONTAINER_NAME, running);
        machine.fake.clear_calls();
        let (code, sentence) = machine.refused(Operation::LaunchUpdater);
        assert_eq!(code, "update_running", "running={running}");
        assert!(sentence.contains(UPDATER_CONTAINER_NAME), "{sentence}");
        assert!(sentence.contains("already in progress"), "{sentence}");
        assert!(
            !machine
                .fake
                .calls()
                .iter()
                .any(|call| matches!(call, DockerCall::RunDetached { .. })),
            "an existing updater container still launched another: {:?}",
            machine.fake.calls()
        );
    }
}

#[test]
fn launch_updater_refuses_when_unconfigured_or_the_image_is_missing() {
    let mut unconfigured = Machine::new("updater-unconfigured");
    unconfigured.reconfigure(|settings| settings.update = None);
    let (code, sentence) = unconfigured.refused(Operation::LaunchUpdater);
    assert_eq!(code, "update_unconfigured");
    assert!(sentence.contains("HOLOSMITH_DEPLOYMENT_ROOT"), "{sentence}");
    assert!(
        !unconfigured
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::RunDetached { .. })),
        "an unconfigured broker launched the updater: {:?}",
        unconfigured.fake.calls()
    );

    let mut missing_image = Machine::new("updater-missing-image");
    missing_image.fake = FakeDocker::new();
    missing_image.broker = Broker::new(
        missing_image.settings.clone(),
        Arc::new(missing_image.fake.clone()),
    );
    let (code, sentence) = missing_image.refused(Operation::LaunchUpdater);
    assert_eq!(code, "update_image_missing");
    assert!(
        sentence.contains("docker compose --profile updater build updater"),
        "{sentence}"
    );
    assert!(
        !missing_image
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::RunDetached { .. })),
        "a missing image still launched the updater: {:?}",
        missing_image.fake.calls()
    );
}

#[test]
fn launch_updater_does_not_widen_the_session_mount_whitelist() {
    let machine = Machine::new("updater-whitelist");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.mounts = vec![MountSpec {
        host: PathBuf::from("/var/run/docker.sock"),
        at: PathBuf::from("/var/run/docker.sock"),
        read_only: false,
        source: MountSource::File,
    }];
    let (code, _) = machine.refused(Operation::CreateSession { session: request });
    assert_eq!(code, "mount_not_allowed");

    assert!(matches!(
        machine.request(2, Operation::LaunchUpdater).outcome,
        Outcome::Started { .. }
    ));
    let launched = machine
        .fake
        .calls()
        .iter()
        .any(|call| matches!(call, DockerCall::RunDetached { arguments, .. } if arguments.iter().any(|word| word.contains("docker.sock"))));
    assert!(launched, "the fixed updater launch lost its socket mount");
}

#[test]
fn launch_updater_refuses_docker_failed_when_container_inspect_fails() {
    let machine = Machine::new("updater-container-inspect-fails");
    machine
        .fake
        .fail_next("Cannot connect to the Docker daemon at unix:///var/run/docker.sock");
    let (code, sentence) = machine.refused(Operation::LaunchUpdater);
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(!sentence.contains("Cannot connect"), "{sentence}");
    assert!(
        !machine.settings.config.data_root.join("update").exists(),
        "a failed container check created the updater directory"
    );
    assert!(
        !machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::RunDetached { .. })),
        "a failed container check still ran the updater: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn launch_updater_refuses_docker_failed_when_image_inspect_fails() {
    let machine = Machine::new("updater-image-inspect-fails");
    machine.fake.fail_next_image_exists(
        "Cannot connect to the Docker daemon at unix:///var/run/docker.sock",
    );
    let (code, sentence) = machine.refused(Operation::LaunchUpdater);
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(!sentence.contains("Cannot connect"), "{sentence}");
    assert!(
        !sentence.contains("not on this machine"),
        "a daemon failure was reported as a missing image: {sentence}"
    );
    assert!(
        !machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::RunDetached { .. })),
        "a failed image check still ran the updater: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn exists_container_refuses_docker_failed_when_container_inspect_fails() {
    let machine = Machine::new("exists-container-inspect-fails");
    machine
        .fake
        .fail_next("permission denied while trying to connect");
    let reply = machine.request(
        3,
        Operation::Exists {
            subject: ExistsSubject::Container,
            name: UPDATER_CONTAINER_NAME.to_string(),
        },
    );
    match reply.outcome {
        Outcome::Refused { code, sentence, .. } => {
            assert_eq!(code, "docker_failed");
            assert!(!sentence.contains("permission denied"), "{sentence}");
        }
        other => panic!("expected a docker refusal, got {other:?}"),
    }
}

#[test]
fn concurrent_updater_launches_serialise_to_one_started_and_one_update_running() {
    let machine = Machine::new("updater-concurrent");
    machine
        .fake
        .set_run_detached_delay(std::time::Duration::from_millis(100));
    let broker = Arc::new(Broker::new(
        machine.settings.clone(),
        Arc::new(machine.fake.clone()),
    ));
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|index| {
            let broker = Arc::clone(&broker);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                broker.handle(Request {
                    id: index + 1,
                    operation: Operation::LaunchUpdater,
                })
            })
        })
        .collect();
    let replies: Vec<Reply> = threads
        .into_iter()
        .map(|thread| thread.join().expect("launch thread"))
        .collect();
    let started = replies
        .iter()
        .filter(|reply| matches!(&reply.outcome, Outcome::Started { name } if name == UPDATER_CONTAINER_NAME))
        .count();
    let running = replies
        .iter()
        .filter(|reply| {
            matches!(&reply.outcome, Outcome::Refused { code, .. } if code == "update_running")
        })
        .count();
    assert_eq!((started, running), (1, 1), "{replies:?}");
    let detached = machine
        .fake
        .calls()
        .into_iter()
        .filter(|call| matches!(call, DockerCall::RunDetached { .. }))
        .count();
    assert_eq!(
        detached,
        1,
        "two concurrent launches reached docker run: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn a_failed_updater_launch_does_not_remove_a_running_container() {
    let machine = Machine::new("updater-failure-running");
    machine
        .fake
        .fail_next_run_detached("the container name is already in use", Some(true));
    let (code, sentence) = machine.refused(Operation::LaunchUpdater);
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(
        machine.fake.container_exists(UPDATER_CONTAINER_NAME),
        "a failed launch removed a running container: {:?}",
        machine.fake.calls()
    );
    assert!(machine.fake.container_running(UPDATER_CONTAINER_NAME));
    assert!(
        !machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::RemoveContainer { .. })),
        "a failed launch removed a running container: {:?}",
        machine.fake.calls()
    );
    let (code, _) = machine.refused(Operation::LaunchUpdater);
    assert_eq!(code, "update_running");
}

#[test]
fn a_failed_updater_launch_removes_the_stopped_container_it_left() {
    let machine = Machine::new("updater-failure-stopped");
    machine
        .fake
        .fail_next_run_detached("the container could not start", Some(false));
    let (code, sentence) = machine.refused(Operation::LaunchUpdater);
    assert_eq!(code, "docker_failed", "{sentence}");
    assert!(
        !machine.fake.container_exists(UPDATER_CONTAINER_NAME),
        "a failed launch left its stopped container behind: {:?}",
        machine.fake.calls()
    );
    assert!(
        machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::RemoveContainer { name } if name == UPDATER_CONTAINER_NAME)),
        "the stopped container was not removed: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn device_fallback_drops_every_requested_device_in_request_order() {
    let machine = Machine::new("device-fallback-all-or-nothing");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let present = machine.root.join("present-device");
    let absent = machine.root.join("absent-device");
    std::fs::write(&present, "").expect("device stand-in");
    machine.set_project_devices(
        "demo",
        &[
            ("present", DeviceBinding::new(&present).gid(993)),
            ("absent", DeviceBinding::new(&absent)),
        ],
    );
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.devices = vec!["present".to_string(), "absent".to_string()];
    match machine
        .request(1, Operation::CreateSession { session: request })
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, "s_0123456789abcdef");
            assert_eq!(unattached_devices, ["present", "absent"]);
        }
        other => panic!("expected Created with unattached devices, got {other:?}"),
    }
    let args = run_args(&machine.fake, "s_0123456789abcdef");
    assert!(
        !args
            .iter()
            .any(|word| word == "--device" || word == "--group-add"),
        "a fallback container carried a device flag: {args:?}"
    );
    assert!(machine.fake.container_exists("s_0123456789abcdef"));
}

#[test]
fn device_configuration_errors_are_not_masked_by_an_absent_device() {
    let machine = Machine::new("device-config-before-absence");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let absent = machine.root.join("absent-device");
    let present = machine.root.join("present-device");
    std::fs::write(&present, "").expect("device stand-in");
    machine.set_project_devices(
        "demo",
        &[
            ("absent", DeviceBinding::new(&absent)),
            (
                "restricted",
                DeviceBinding::new(&present).restricted_to(vec!["elsewhere".to_string()]),
            ),
        ],
    );
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.devices = vec!["absent".to_string(), "nope".to_string()];
    let (code, sentence) = machine.refused(Operation::CreateSession {
        session: request.clone(),
    });
    assert_eq!(code, "unknown_device", "{sentence}");
    request.devices = vec!["restricted".to_string(), "absent".to_string()];
    let (code, sentence) = machine.refused(Operation::CreateSession { session: request });
    assert_eq!(code, "device_not_allowed", "{sentence}");
    assert!(
        !machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::CreateContainer { .. })),
        "a config refusal still asked Docker to create a container: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn companion_device_failures_remain_hard_refusals() {
    let machine = Machine::new("companion-device-refusal");
    let absent = machine.root.join("absent-companion-device");
    let present = machine.root.join("present-companion-device");
    std::fs::write(&present, "").expect("device stand-in");
    machine.set_project_devices(
        "demo",
        &[
            ("absent", DeviceBinding::new(&absent)),
            (
                "restricted",
                DeviceBinding::new(&present).restricted_to(vec!["elsewhere".to_string()]),
            ),
        ],
    );
    let mut companion =
        machine.project_with_companion("demo", "fire", "FROM holosmith-base:test\n");
    companion.devices = vec!["absent".to_string()];
    let (code, sentence) = machine.refused(Operation::BuildCompanionImage {
        project: "demo".to_string(),
        companion: companion.clone(),
        force: false,
    });
    assert_eq!(code, "device_absent", "{sentence}");
    let (code, sentence) = machine.refused(Operation::CreateCompanion {
        session_id: "0123456789abcdef".to_string(),
        project: "demo".to_string(),
        companion: companion.clone(),
    });
    assert_eq!(code, "device_absent", "{sentence}");
    companion.devices = vec!["absent".to_string(), "restricted".to_string()];
    let (code, sentence) = machine.refused(Operation::CreateCompanion {
        session_id: "0123456789abcdef".to_string(),
        project: "demo".to_string(),
        companion,
    });
    assert_eq!(code, "device_not_allowed", "{sentence}");
    assert!(
        !machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::RunDetached { .. })),
        "a companion device refusal still started a container: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn docker_create_refusal_with_devices_retries_once_without_devices_and_cleans_up() {
    let machine = Machine::new("device-create-retry");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let device = machine.root.join("device");
    std::fs::write(&device, "").expect("device stand-in");
    machine.set_project_devices("demo", &[("esp32", DeviceBinding::new(&device))]);
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.devices = vec!["esp32".to_string()];
    machine
        .fake
        .fail_next_create("device rejected", Some(false));
    match machine
        .request(1, Operation::CreateSession { session: request })
        .outcome
    {
        Outcome::Created {
            name,
            unattached_devices,
        } => {
            assert_eq!(name, "s_0123456789abcdef");
            assert_eq!(unattached_devices, ["esp32"]);
        }
        other => panic!("expected Created with unattached devices, got {other:?}"),
    }
    assert_eq!(machine.fake.create_attempts(), 2);
    let args = last_run_args(&machine.fake, "s_0123456789abcdef");
    assert!(
        !args
            .iter()
            .any(|word| word == "--device" || word == "--group-add"),
        "the retried container carried a device flag: {args:?}"
    );
    let calls = machine.fake.calls();
    let removed_at = calls
        .iter()
        .position(|call| matches!(call, DockerCall::RemoveContainer { name } if name == "s_0123456789abcdef"))
        .expect("the half-created container was not removed");
    let created_at = calls
        .iter()
        .position(|call| matches!(call, DockerCall::CreateContainer { name, .. } if name == "s_0123456789abcdef"))
        .expect("the retried container was not created");
    assert!(
        removed_at < created_at,
        "the half-created container was not removed before the retry: {calls:?}"
    );
    assert!(machine.fake.container_exists("s_0123456789abcdef"));
}

#[test]
fn no_device_retry_failure_is_returned_and_leaves_no_container() {
    let machine = Machine::new("device-create-retry-fails");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let device = machine.root.join("device");
    std::fs::write(&device, "").expect("device stand-in");
    machine.set_project_devices("demo", &[("esp32", DeviceBinding::new(&device))]);
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.devices = vec!["esp32".to_string()];
    machine
        .fake
        .fail_next_create("first create refused", Some(false));
    machine.fake.fail_next_create("retry create refused", None);
    let (code, sentence) = machine.refused(Operation::CreateSession { session: request });
    assert_eq!(code, "docker_failed", "{sentence}");
    assert_eq!(machine.fake.create_attempts(), 2);
    assert!(
        !machine.fake.container_exists("s_0123456789abcdef"),
        "a failed retry left a container behind: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn create_refusal_without_requested_devices_does_not_retry() {
    let machine = Machine::new("create-no-devices-no-retry");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let request = machine.session_request("demo", "0123456789abcdef");
    machine.fake.fail_next_create("create refused", Some(false));
    let (code, _) = machine.refused(Operation::CreateSession { session: request });
    assert_eq!(code, "docker_failed");
    assert_eq!(machine.fake.create_attempts(), 1);
    assert!(
        !machine.fake.container_exists("s_0123456789abcdef"),
        "a failed create left a container behind: {:?}",
        machine.fake.calls()
    );
}

#[test]
fn validation_fallback_create_failure_does_not_retry() {
    let machine = Machine::new("fallback-create-fails");
    machine.project_with_recipe("demo", "FROM holosmith-base:test\n");
    let absent = machine.root.join("absent-device");
    machine.set_project_devices("demo", &[("esp32", DeviceBinding::new(&absent))]);
    let mut request = machine.session_request("demo", "0123456789abcdef");
    request.devices = vec!["esp32".to_string()];
    machine.fake.fail_next_create("create refused", None);
    let (code, _) = machine.refused(Operation::CreateSession { session: request });
    assert_eq!(code, "docker_failed");
    assert_eq!(machine.fake.create_attempts(), 1);
    assert!(
        !machine.fake.container_exists("s_0123456789abcdef"),
        "a failed fallback create left a container behind: {:?}",
        machine.fake.calls()
    );
}
