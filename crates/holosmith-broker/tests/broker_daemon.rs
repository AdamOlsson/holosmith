//! Real-daemon integration for the broker's semantic interface over its Unix socket.
//!
//! This case needs a reachable Docker daemon and an existing test image (`HOLOSMITH_TEST_IMAGE`, default
//! `pi-agent:local`, or `holosmith-base:<version>`). Without either it prints one `SKIP` line and returns: the fake
//! adapter suite is the daemon-free proof of the same policy and request shapes.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use holosmith_broker::docker::{Docker, HostDocker};
use holosmith_broker::{Broker, Settings, server};
use holosmith_core::broker_protocol::{
    CompanionRequest, ExistsSubject, InspectSubject, NetworkKind, Operation, Outcome, ProxyKind,
    Reply, Request, SessionRequest, read_frame, write_frame,
};
use holosmith_core::config::{Config, Egress};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A container this test created itself: removed on drop, and never a foreign one.
struct FixtureContainer {
    name: String,
}

impl Drop for FixtureContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .status();
    }
}

fn scratch(label: &str) -> Scratch {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root");
    let path = repo
        .join("target")
        .join(format!("broker-daemon-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("scratch dir");
    Scratch(path)
}

fn write_executable(path: &Path, text: &str) {
    std::fs::write(path, text).expect("script file");
    let mut permissions = std::fs::metadata(path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("chmod");
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("fixture directory");
    for entry in std::fs::read_dir(from).expect("fixture directory reads") {
        let entry = entry.expect("fixture entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture entry type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("fixture file copy");
        }
    }
}

fn pick_image(docker: &HostDocker) -> Option<String> {
    let configured =
        std::env::var("HOLOSMITH_TEST_IMAGE").unwrap_or_else(|_| "pi-agent:local".to_string());
    if <HostDocker as Docker>::image_exists(docker, &configured).unwrap_or(false) {
        return Some(configured);
    }
    let base = holosmith_core::version::base_image();
    if <HostDocker as Docker>::image_exists(docker, &base).unwrap_or(false) {
        return Some(base);
    }
    None
}

#[test]
fn broker_socket_creates_session_proxy_network_and_companion_on_a_real_daemon() {
    let docker = HostDocker::new(None);
    if docker.image_arch().is_err() {
        eprintln!("SKIP broker_daemon: no Docker daemon answers on this machine");
        return;
    }
    let Some(test_image) = pick_image(&docker) else {
        eprintln!("SKIP broker_daemon: no test image is present on the daemon");
        return;
    };

    let scratch = scratch("integration");
    let root = scratch.0.clone();
    let data = root.join("data");
    let projects = root.join("projects");
    std::fs::create_dir_all(&data).expect("data root");
    std::fs::create_dir_all(data.join("secrets")).expect("secrets dir");
    std::fs::write(data.join("secrets/keys.toml"), "").expect("keys file");
    let helper = root.join("helper");
    write_executable(&helper, "#!/bin/sh\nexec sleep 30\n");

    let project_root = projects.join("bskproject");
    std::fs::create_dir_all(project_root.join(".git/hooks")).expect("project git");
    std::fs::write(project_root.join(".git/config"), "").expect("project config");
    std::fs::create_dir_all(project_root.join("docker")).expect("companion recipes");
    std::fs::write(
        project_root.join("docker/companion.Dockerfile"),
        format!("FROM {test_image}\nCMD [\"sleep\", \"30\"]\n"),
    )
    .expect("companion recipe");
    let session_id = "bsk0123456789abcdef";
    std::fs::create_dir_all(projects.join(".worktrees").join(session_id)).expect("worktree");
    let home = data.join("sessions").join(session_id).join("pi-home");
    std::fs::create_dir_all(&home).expect("pi home");

    let config = Config {
        data_root: data.clone(),
        projects_root: projects.clone(),
        base_image: test_image.clone(),
        container_cpus: 1,
        container_memory_mb: 512,
        container_pids: 64,
        egress: Egress {
            allow: vec!["crates.io".to_string()],
        },
        ..Config::default()
    };
    let settings = Settings::new(config, helper.clone());
    let broker = Arc::new(Broker::new(settings, Arc::new(docker.clone())));
    let socket_root = std::env::temp_dir().join(format!("hsb-daemon-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&socket_root);
    let socket = socket_root.join("run/broker.sock");
    let serve_broker = Arc::clone(&broker);
    let serve_socket = socket.clone();
    let server = std::thread::spawn(move || {
        let _ = server::serve(&serve_socket, serve_broker);
    });
    // Wait for the listener to bind, then require the admin-socket discipline: 0700 directory, 0600 socket.
    for _ in 0..200 {
        if UnixStream::connect(&socket).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        UnixStream::connect(&socket).is_ok(),
        "the broker socket at {} never became connectable",
        socket.display()
    );
    assert_eq!(
        std::fs::metadata(socket.parent().expect("socket parent"))
            .expect("run dir metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(&socket)
            .expect("socket metadata")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(
        server::listen(&socket).is_err(),
        "a second broker listener replaced a live socket"
    );

    let call = |operation: Operation| -> Outcome {
        let mut stream = UnixStream::connect(&socket).expect("connect broker socket");
        let request = Request { id: 1, operation };
        write_frame(&mut stream, &request).expect("write request");
        let reply: Reply = read_frame(&mut stream)
            .expect("read reply")
            .expect("one reply");
        reply.outcome
    };

    let network = NetworkKind::Session {
        session_id: session_id.to_string(),
    };
    assert!(matches!(
        call(Operation::EnsureNetwork {
            network: network.clone()
        }),
        Outcome::Ok
    ));
    assert!(
        broker
            .handle(Request {
                id: 2,
                operation: Operation::Exists {
                    subject: ExistsSubject::Image,
                    name: test_image.clone(),
                },
            })
            .outcome
            .eq(&Outcome::Exists { exists: true })
    );

    let session = SessionRequest {
        session_id: session_id.to_string(),
        project: "bskproject".to_string(),
        model: "claude-sonnet-4.5".to_string(),
        thinking: "high".to_string(),
        helper: helper.clone(),
        runtime: None,
        devices: Vec::new(),
        subagents: false,
        mounts: Vec::new(),
    };
    match call(Operation::CreateSession { session }) {
        Outcome::Created { name } => {
            assert_eq!(name, format!("s_{session_id}"));
            let inspected = Command::new("docker")
                .args(["inspect", "--format", "{{json .Config.Cmd}}", &name])
                .output()
                .expect("docker inspect");
            let cmd = String::from_utf8_lossy(&inspected.stdout);
            assert!(
                cmd.contains("pty") && cmd.contains("--protocol"),
                "the mounted session helper command does not run pty: {cmd}"
            );
        }
        other => panic!("CreateSession answered {other:?}"),
    }
    match call(Operation::StartSession {
        session_id: session_id.to_string(),
    }) {
        Outcome::Started { name } => assert_eq!(name, format!("s_{session_id}")),
        other => panic!("StartSession answered {other:?}"),
    }
    match call(Operation::Inspect {
        subject: InspectSubject::Container,
        name: format!("s_{session_id}"),
    }) {
        Outcome::ContainerState { exists, .. } => assert!(exists),
        other => panic!("Inspect container answered {other:?}"),
    }
    let container_name = format!("s_{session_id}");
    let inspect = |format: &str| {
        let output = Command::new("docker")
            .args(["inspect", "--format", format, &container_name])
            .output()
            .expect("docker inspect");
        assert!(output.status.success(), "docker inspect {format} failed");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };
    assert_eq!(inspect("{{.Config.WorkingDir}}"), "/work");
    assert_eq!(inspect("{{.HostConfig.AutoRemove}}"), "true");
    assert_eq!(inspect("{{.HostConfig.Init}}"), "true");
    assert_eq!(
        inspect("{{.HostConfig.NetworkMode}}"),
        format!("agents_{session_id}")
    );
    assert_eq!(inspect("{{.HostConfig.Privileged}}"), "false");
    assert_eq!(inspect("{{len .HostConfig.CapAdd}}"), "0");
    assert!(inspect("{{.HostConfig.CapDrop}}").contains("ALL"));
    assert!(
        inspect("{{.HostConfig.SecurityOpt}}").contains("no-new-privileges"),
        "no-new-privileges is missing"
    );
    assert_eq!(
        inspect("{{.HostConfig.NanoCpus}}"),
        "1000000000".to_string()
    );
    assert_eq!(
        inspect("{{.HostConfig.Memory}}"),
        (512_u64 * 1024 * 1024).to_string()
    );
    assert_eq!(inspect("{{.HostConfig.PidsLimit}}"), "64");
    let binds = inspect("{{json .HostConfig.Binds}}");
    assert!(!binds.contains("docker.sock"), "{binds}");
    assert_eq!(inspect("{{len .HostConfig.Binds}}"), "6", "{binds}");
    assert!(
        binds.contains(&format!("{}:", helper.display())),
        "the helper is not mounted: {binds}"
    );
    assert!(
        binds.contains(&format!("{}:", helper.display())) && binds.contains(":ro"),
        "the helper mount is not read-only: {binds}"
    );
    let env = inspect("{{json .Config.Env}}");
    assert!(env.contains("GIT_CONFIG_GLOBAL="), "{env}");
    for forbidden in [
        "SSH_AUTH_SOCK",
        "GIT_ASKPASS",
        "GIT_SSH_COMMAND",
        "GIT_CONFIG=",
    ] {
        assert!(
            !env.contains(forbidden),
            "{forbidden} reached the session: {env}"
        );
    }

    // Create a companion image through the broker and then its container on the session network.
    let companion = CompanionRequest {
        name: "companion".to_string(),
        dockerfile: "docker/companion.Dockerfile".to_string(),
        runtime: None,
        devices: Vec::new(),
        mounts: Vec::new(),
    };
    let companion_image = match call(Operation::BuildCompanionImage {
        project: "bskproject".to_string(),
        companion: companion.clone(),
        force: false,
    }) {
        Outcome::Built { images, .. } => images.first().cloned(),
        other => panic!("BuildCompanionImage answered {other:?}"),
    };
    let companion_container = match call(Operation::CreateCompanion {
        session_id: session_id.to_string(),
        project: "bskproject".to_string(),
        companion,
    }) {
        Outcome::Created { name } => {
            assert!(name.contains("companion"), "{name}");
            name
        }
        other => panic!("CreateCompanion answered {other:?}"),
    };
    let companion_inspect = Command::new("docker")
        .args([
            "inspect",
            "--format",
            "{{json .NetworkSettings.Networks}}",
            &companion_container,
        ])
        .output()
        .expect("docker inspect companion");
    assert!(
        companion_inspect.status.success(),
        "the companion container is not there: {}",
        String::from_utf8_lossy(&companion_inspect.stderr)
    );
    let companion_networks: serde_json::Value = serde_json::from_slice(&companion_inspect.stdout)
        .expect("the companion's networks are JSON");
    let session_network = companion_networks
        .get(format!("agents_{session_id}"))
        .unwrap_or_else(|| {
            panic!("the companion is not on the session network: {companion_networks}")
        });
    let aliases = session_network
        .get("Aliases")
        .and_then(serde_json::Value::as_array)
        .unwrap_or_else(|| panic!("the session network carries no aliases: {session_network}"));
    assert!(
        aliases
            .iter()
            .any(|alias| alias.as_str() == Some("companion")),
        "the companion's network alias is not `companion`: {aliases:?}"
    );
    let companion_hardening = Command::new("docker")
        .args([
            "inspect",
            "--format",
            "{{.HostConfig.CapDrop}} {{.HostConfig.SecurityOpt}} {{.HostConfig.Privileged}}",
            &companion_container,
        ])
        .output()
        .expect("docker inspect companion hardening");
    let companion_hardening = String::from_utf8_lossy(&companion_hardening.stdout);
    assert!(
        companion_hardening.contains("ALL")
            && companion_hardening.contains("no-new-privileges")
            && companion_hardening.trim().ends_with("false"),
        "the companion is not hardened: {companion_hardening}"
    );

    // Attach the egress proxy fixture to the session network and detach it again.
    //
    // The proxy is Compose-owned rather than started here, so this test creates only its own fixture and never
    // touches a container it did not create: a container already holding the fixed name skips just this arm.
    let proxy_fixture = "egress-proxy".to_string();
    let fixture_exists = <HostDocker as Docker>::container_state(&docker, &proxy_fixture)
        .is_ok_and(|state| state.exists);
    let _fixture = if fixture_exists {
        eprintln!(
            "SKIP broker_daemon attach arm: a container named {proxy_fixture} already exists on this machine"
        );
        None
    } else {
        let started = Command::new("docker")
            .args([
                "run",
                "-d",
                "--name",
                &proxy_fixture,
                &test_image,
                "sleep",
                "30",
            ])
            .status();
        if started.is_ok_and(|status| status.success()) {
            let guard = FixtureContainer {
                name: proxy_fixture.clone(),
            };
            match call(Operation::AttachProxy {
                session_id: session_id.to_string(),
                proxy: ProxyKind::Egress,
            }) {
                Outcome::Joined { joined } => assert!(joined),
                other => panic!("AttachProxy answered {other:?}"),
            }
            let inspect = Command::new("docker")
                .args([
                    "inspect",
                    "--format",
                    "{{json .NetworkSettings.Networks}}",
                    &proxy_fixture,
                ])
                .output()
                .expect("docker inspect proxy fixture");
            let networks: serde_json::Value =
                serde_json::from_slice(&inspect.stdout).expect("the proxy's networks are JSON");
            let joined = networks
                .get(format!("agents_{session_id}"))
                .unwrap_or_else(|| panic!("the proxy is not on the session network: {networks}"));
            let aliases = joined
                .get("Aliases")
                .and_then(serde_json::Value::as_array)
                .unwrap_or_else(|| panic!("the session network carries no aliases: {joined}"));
            assert!(
                aliases
                    .iter()
                    .any(|alias| alias.as_str() == Some("egress-proxy")),
                "the proxy's alias is not `egress-proxy`: {aliases:?}"
            );
            match call(Operation::DetachProxy {
                session_id: session_id.to_string(),
                proxy: ProxyKind::Egress,
            }) {
                Outcome::Joined { joined } => assert!(!joined),
                other => panic!("DetachProxy answered {other:?}"),
            }
            Some(guard)
        } else {
            eprintln!(
                "SKIP broker_daemon attach arm: could not create the proxy fixture container"
            );
            None
        }
    };

    // Teardown through the semantic interface.
    let _ = call(Operation::StopSession {
        session_id: session_id.to_string(),
    });
    let _ = call(Operation::RemoveSession {
        session_id: session_id.to_string(),
    });
    let companion_gone = Command::new("docker")
        .args(["inspect", &companion_container])
        .output()
        .expect("docker inspect companion after teardown");
    assert!(
        !companion_gone.status.success(),
        "removing the session left its companion container behind"
    );
    let _ = call(Operation::Sweep {
        prefix: "s_".to_string(),
    });
    let _ = call(Operation::RemoveNetwork { network });

    let _ = std::fs::remove_dir_all(&socket_root);
    drop(server);
    if let Some(image) = companion_image {
        let _ = Command::new("docker")
            .args(["image", "rm", "--force", &image])
            .status();
    }
}

#[test]
fn self_test_passes_on_a_real_daemon_and_removes_its_network() {
    let docker = HostDocker::new(None);
    if docker.image_arch().is_err() {
        eprintln!("SKIP broker_daemon: no Docker daemon answers on this machine");
        return;
    }
    let Some(test_image) = pick_image(&docker) else {
        eprintln!("SKIP broker_daemon: no test image is present on the daemon");
        return;
    };
    let scratch = scratch("selftest");
    let root = scratch.0.clone();
    let data = root.join("data");
    let projects = root.join("projects");
    std::fs::create_dir_all(&data).expect("data root");
    std::fs::create_dir_all(&projects).expect("projects root");
    let helper = root.join("helper");
    write_executable(&helper, "#!/bin/sh\nexit 0\n");
    let config = Config {
        data_root: data,
        projects_root: projects,
        base_image: test_image,
        ..Config::default()
    };
    let settings = Settings::new(config, helper);
    let run = holosmith_broker::selftest::run(&settings, &docker);
    match &run.outcome {
        holosmith_broker::selftest::Outcome::Passed => {}
        holosmith_broker::selftest::Outcome::Unknown(sentence) => {
            eprintln!("SKIP broker_daemon: the probe could not run ({sentence})");
            return;
        }
        holosmith_broker::selftest::Outcome::Failed(sentence) => {
            panic!("this machine's internal network reached something: {sentence}")
        }
    }
    assert!(
        !<HostDocker as Docker>::network_exists(&docker, "holosmith-selftest").unwrap_or(true),
        "the temporary probe network outlived the run"
    );
    assert!(
        run.diagnostics
            .iter()
            .any(|line| line.message.contains("egress proxy")),
        "the self-test produced no egress diagnostic: {:?}",
        run.diagnostics
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn holosmith_artifact() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("HOLOSMITH_TEST_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = env!("HOLOSMITH_TARGET");
    [
        repo.join("dist").join(target).join("holosmith"),
        repo.join("target").join(target).join("release/holosmith"),
        repo.join("target/debug/holosmith"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

#[test]
fn the_holosmith_artifact_supports_the_session_and_proxy_subcommands() {
    let Some(artifact) = holosmith_artifact() else {
        eprintln!(
            "SKIP broker_daemon: no holosmith artifact on this machine to check its subcommands"
        );
        return;
    };
    for arguments in [
        &["pty", "--help"][..],
        &["proxy", "egress", "--help"][..],
        &["proxy", "key", "--help"][..],
        &["proxy", "mcp", "--help"][..],
    ] {
        let output = Command::new(&artifact)
            .args(arguments)
            .output()
            .unwrap_or_else(|error| panic!("{} could not run: {error}", artifact.display()));
        assert!(
            output.status.success(),
            "{} {} failed: {}",
            artifact.display(),
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn fixture_companion_project_builds_and_runs_on_a_real_daemon() {
    let docker = HostDocker::new(None);
    if docker.image_arch().is_err() {
        eprintln!("SKIP broker_daemon: no Docker daemon answers on this machine");
        return;
    }
    let Some(test_image) = pick_image(&docker) else {
        eprintln!("SKIP broker_daemon: no test image is present on the daemon");
        return;
    };
    let scratch = scratch("companion-fixture");
    let root = scratch.0.clone();
    let data = root.join("data");
    let projects = root.join("projects");
    std::fs::create_dir_all(&data).expect("data root");
    std::fs::create_dir_all(data.join("secrets")).expect("secrets dir");
    std::fs::write(data.join("secrets/keys.toml"), "").expect("keys file");
    let helper = root.join("helper");
    write_executable(&helper, "#!/bin/sh\nexit 0\n");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../holosmith-controller/tests/fixtures/companion-project");
    let project_root = projects.join("companion-project");
    copy_tree(&fixture, &project_root);
    let project_file =
        holosmith_core::project::read(&project_root).expect("the fixture project file parses");
    assert_eq!(
        project_file
            .companions
            .iter()
            .map(|companion| companion.name.as_str())
            .collect::<Vec<_>>(),
        ["db", "cache"]
    );
    let session_id = "bsccompanion00001".to_string();
    let network = NetworkKind::Session {
        session_id: session_id.clone(),
    };
    let config = Config {
        data_root: data,
        projects_root: projects,
        base_image: test_image.clone(),
        ..Config::default()
    };
    let settings = Settings::new(config, helper);
    let broker = Broker::new(settings, Arc::new(docker.clone()));
    let call =
        |operation: Operation| -> Outcome { broker.handle(Request { id: 1, operation }).outcome };
    assert!(matches!(
        call(Operation::EnsureNetwork { network }),
        Outcome::Ok
    ));
    let mut images = Vec::new();
    let mut containers = Vec::new();
    for companion in &project_file.companions {
        let request = CompanionRequest {
            name: companion.name.clone(),
            dockerfile: companion.dockerfile.clone(),
            runtime: companion
                .runtime
                .as_ref()
                .map(|runtime| runtime.as_str().to_string()),
            devices: companion
                .devices
                .iter()
                .map(|device| device.as_str().to_string())
                .collect(),
            mounts: Vec::new(),
        };
        let image = match call(Operation::BuildCompanionImage {
            project: "companion-project".to_string(),
            companion: request.clone(),
            force: true,
        }) {
            Outcome::Built { images, .. } => images
                .first()
                .cloned()
                .unwrap_or_else(|| panic!("no image built for companion {}", companion.name)),
            other => panic!(
                "BuildCompanionImage for {} answered {other:?}",
                companion.name
            ),
        };
        assert!(
            image.starts_with(&format!("hs-companion-project-{}:", companion.name)),
            "{image}"
        );
        images.push(image);
        let container = match call(Operation::CreateCompanion {
            session_id: session_id.clone(),
            project: "companion-project".to_string(),
            companion: request,
        }) {
            Outcome::Created { name } => name,
            other => panic!("CreateCompanion for {} answered {other:?}", companion.name),
        };
        let inspected = Command::new("docker")
            .args([
                "inspect",
                "--format",
                "{{json .NetworkSettings.Networks}}",
                &container,
            ])
            .output()
            .expect("docker inspect fixture companion");
        assert!(
            inspected.status.success(),
            "fixture companion {container} is not there: {}",
            String::from_utf8_lossy(&inspected.stderr)
        );
        let networks: serde_json::Value =
            serde_json::from_slice(&inspected.stdout).expect("network JSON");
        let joined = networks
            .get(format!("agents_{session_id}"))
            .unwrap_or_else(|| panic!("{container} did not join the session network: {networks}"));
        let aliases = joined
            .get("Aliases")
            .and_then(serde_json::Value::as_array)
            .unwrap_or_else(|| panic!("{container} has no aliases: {joined}"));
        assert!(
            aliases
                .iter()
                .any(|alias| alias.as_str() == Some(companion.name.as_str())),
            "{container} is missing alias {}: {aliases:?}",
            companion.name
        );
        let hardening = Command::new("docker")
            .args([
                "inspect",
                "--format",
                "{{.HostConfig.CapDrop}} {{.HostConfig.SecurityOpt}} {{.HostConfig.Privileged}}",
                &container,
            ])
            .output()
            .expect("docker inspect fixture companion hardening");
        let hardening = String::from_utf8_lossy(&hardening.stdout);
        assert!(
            hardening.contains("ALL")
                && hardening.contains("no-new-privileges")
                && hardening.trim().ends_with("false"),
            "{container} is not hardened: {hardening}"
        );
        containers.push(container);
    }
    assert!(matches!(
        call(Operation::RemoveCompanions {
            session_id: session_id.clone(),
        }),
        Outcome::Ok
    ));
    for container in &containers {
        let gone = Command::new("docker")
            .args(["inspect", container])
            .output()
            .expect("docker inspect after RemoveCompanions");
        assert!(
            !gone.status.success(),
            "RemoveCompanions left {container} behind"
        );
    }
    let _ = call(Operation::RemoveNetwork {
        network: NetworkKind::Session {
            session_id: session_id.clone(),
        },
    });
    for image in images {
        let _ = Command::new("docker")
            .args(["image", "rm", "--force", &image])
            .status();
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn attached_session_streams_its_stdin_stdout_and_exit_over_the_broker_socket() {
    let docker = HostDocker::new(None);
    if docker.image_arch().is_err() {
        eprintln!("SKIP broker_daemon: no Docker daemon answers on this machine");
        return;
    }
    let Some(test_image) = pick_image(&docker) else {
        eprintln!("SKIP broker_daemon: no test image is present on the daemon");
        return;
    };
    let scratch = scratch("attach");
    let root = scratch.0.clone();
    let data = root.join("data");
    let projects = root.join("projects");
    std::fs::create_dir_all(&data).expect("data root");
    std::fs::create_dir_all(data.join("secrets")).expect("secrets dir");
    std::fs::write(data.join("secrets/keys.toml"), "").expect("keys file");
    let helper = root.join("helper");
    write_executable(
        &helper,
        "#!/bin/sh\nprintf ready\nIFS= read -r line\nprintf 'got:%s' \"$line\"\nexit 3\n",
    );
    let project_root = projects.join("attproject");
    std::fs::create_dir_all(project_root.join(".git/hooks")).expect("project git");
    std::fs::write(project_root.join(".git/config"), "").expect("project config");
    std::fs::create_dir_all(project_root.join("docker")).expect("recipe dir");
    std::fs::write(
        project_root.join("docker/Dockerfile"),
        format!("FROM {test_image}\n"),
    )
    .expect("recipe");
    let session_id = "bka0123456789abcd";
    std::fs::create_dir_all(projects.join(".worktrees").join(session_id)).expect("worktree");
    std::fs::create_dir_all(data.join("sessions").join(session_id).join("pi-home")).expect("home");
    let config = Config {
        data_root: data,
        projects_root: projects,
        base_image: test_image.clone(),
        ..Config::default()
    };
    let settings = Settings::new(config, helper.clone());
    let broker = Arc::new(Broker::new(settings, Arc::new(docker.clone())));
    let socket_root = std::env::temp_dir().join(format!("hsb-attach-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&socket_root);
    let socket = socket_root.join("run/broker.sock");
    let serve_broker = Arc::clone(&broker);
    let serve_socket = socket.clone();
    std::thread::spawn(move || {
        let _ = server::serve(&serve_socket, serve_broker);
    });
    for _ in 0..200 {
        if UnixStream::connect(&socket).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let network = NetworkKind::Session {
        session_id: session_id.to_string(),
    };
    let mut control = UnixStream::connect(&socket).expect("connect");
    let calls = [
        (1, Operation::EnsureNetwork { network }),
        (
            2,
            Operation::CreateSession {
                session: SessionRequest {
                    session_id: session_id.to_string(),
                    project: "attproject".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    helper: helper.clone(),
                    runtime: None,
                    devices: Vec::new(),
                    subagents: false,
                    mounts: Vec::new(),
                },
            },
        ),
    ];
    for (id, operation) in calls {
        write_frame(&mut control, &Request { id, operation }).expect("write");
        let reply: Reply = read_frame(&mut control).expect("read").expect("reply");
        assert!(
            !matches!(reply.outcome, Outcome::Refused { .. }),
            "setup answered {reply:?}"
        );
    }
    write_frame(
        &mut control,
        &Request {
            id: 3,
            operation: Operation::AttachSession {
                session_id: session_id.to_string(),
            },
        },
    )
    .expect("write attach");
    let reply: Reply = read_frame(&mut control)
        .expect("read attach")
        .expect("reply");
    assert!(
        matches!(reply.outcome, Outcome::Attached { .. }),
        "{reply:?}"
    );
    let mut stream = control;
    let mut output = Vec::new();
    let mut wrote = false;
    let code = loop {
        let message = read_frame::<_, holosmith_core::broker_protocol::StreamMessage>(&mut stream)
            .expect("read stream")
            .expect("stream frame");
        match message {
            holosmith_core::broker_protocol::StreamMessage::Output { bytes } => {
                output.extend_from_slice(&bytes);
                if !wrote && String::from_utf8_lossy(&output).contains("ready") {
                    wrote = true;
                    write_frame(
                        &mut stream,
                        &holosmith_core::broker_protocol::StreamMessage::Input {
                            bytes: b"hello\n".to_vec(),
                        },
                    )
                    .expect("write input");
                }
            }
            holosmith_core::broker_protocol::StreamMessage::Error { .. } => {}
            holosmith_core::broker_protocol::StreamMessage::Exited { code } => break code,
            holosmith_core::broker_protocol::StreamMessage::Input { .. } => {}
        }
    };
    let text = String::from_utf8_lossy(&output);
    assert!(text.contains("ready"), "{text}");
    assert!(text.contains("got:hello"), "{text}");
    assert_eq!(code, 3, "the container's exit code");
    let mut cleanup = UnixStream::connect(&socket).expect("connect cleanup");
    for (id, operation) in [
        (
            4,
            Operation::RemoveSession {
                session_id: session_id.to_string(),
            },
        ),
        (
            5,
            Operation::RemoveNetwork {
                network: NetworkKind::Session {
                    session_id: session_id.to_string(),
                },
            },
        ),
    ] {
        write_frame(&mut cleanup, &Request { id, operation }).expect("write cleanup");
        let _: Reply = read_frame(&mut cleanup).expect("read").expect("reply");
    }
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&socket_root);
}

#[test]
fn worktree_ownership_adoption_returns_a_root_written_tree_to_the_host_owner() {
    use std::os::unix::fs::MetadataExt as _;

    let docker = HostDocker::new(None);
    if docker.image_arch().is_err() {
        eprintln!("SKIP broker_daemon: no Docker daemon answers on this machine");
        return;
    }
    let Some(test_image) = pick_image(&docker) else {
        eprintln!("SKIP broker_daemon: no test image is present on the daemon");
        return;
    };
    let scratch = scratch("owner");
    let root = scratch.0.clone();
    let data = root.join("data");
    let projects = root.join("projects");
    let project_root = projects.join("ownerproject");
    let session_id = "0123456789abcdef";
    let worktree = projects.join(".worktrees").join(session_id);
    std::fs::create_dir_all(&data).expect("data root");
    std::fs::create_dir_all(project_root.join(".git/hooks")).expect("project git");
    std::fs::write(project_root.join(".git/config"), "").expect("project config");
    std::fs::create_dir_all(worktree.join("host-dir/nested")).expect("worktree");
    std::fs::write(worktree.join("host.txt"), "host\n").expect("host file");
    std::fs::write(worktree.join("host-dir/nested/host-uid.txt"), "uid1000\n")
        .expect("uid 1000 nested file");
    let owner = std::fs::symlink_metadata(&worktree)
        .expect("worktree metadata")
        .uid();
    let group = std::fs::symlink_metadata(&worktree)
        .expect("worktree metadata")
        .gid();

    // A root-in-userns session's passthrough writes host-root-owned files and dirs, and overwrites an existing
    // host file (which keeps the host owner).
    let status = Command::new("docker")
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            "--user",
            "0:0",
            "--entrypoint",
            "sh",
            "-v",
        ])
        .arg(format!("{}:/work", worktree.display()))
        .arg(&test_image)
        .args([
            "-c",
            "mkdir -p /work/root-dir/nested && chmod 700 /work/root-dir && \
             printf root > /work/root-dir/nested/root-file && \
             printf root > /work/root-file && printf rewritten > /work/host.txt && \
             chown 1000:1000 /work/host-dir/nested/host-uid.txt && \
             chown 0:0 /work/host-dir/nested",
        ])
        .status()
        .expect("root helper runs");
    assert!(status.success(), "the root-owned fixture could not be made");
    let root_owned = std::fs::symlink_metadata(worktree.join("root-dir")).expect("root dir meta");
    if root_owned.uid() == owner {
        eprintln!(
            "SKIP broker_daemon: this daemon's containers do not write host-root-owned files"
        );
        let _ = std::fs::remove_dir_all(&root);
        return;
    }

    let config = Config {
        data_root: data,
        projects_root: projects,
        base_image: test_image,
        ..Config::default()
    };
    let settings = Settings::new(config, root.join("helper"));
    let broker = Broker::new(settings, Arc::new(docker));
    let reply = broker.handle(Request {
        id: 1,
        operation: Operation::AdoptWorktree {
            session_id: session_id.to_string(),
            project: "ownerproject".to_string(),
            owner_uid: owner,
            owner_gid: group,
        },
    });
    assert_eq!(reply.outcome, Outcome::Ok, "{reply:?}");

    let mut pending = vec![worktree.clone()];
    while let Some(path) = pending.pop() {
        let metadata = std::fs::symlink_metadata(&path).expect("entry metadata");
        assert_eq!(
            (metadata.uid(), metadata.gid()),
            (owner, group),
            "{} is not owned by the host worktree owner",
            path.display()
        );
        if metadata.is_dir() {
            for entry in std::fs::read_dir(&path).expect("entry listing") {
                pending.push(entry.expect("entry").path());
            }
        }
    }
    assert_eq!(
        std::fs::read_to_string(worktree.join("root-dir/nested/root-file"))
            .expect("root content kept"),
        "root"
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("host.txt")).expect("host content kept"),
        "rewritten"
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("host-dir/nested/host-uid.txt"))
            .expect("uid-1000 content kept"),
        "uid1000\n"
    );

    // A second adoption is idempotent.
    let again = broker.handle(Request {
        id: 2,
        operation: Operation::AdoptWorktree {
            session_id: session_id.to_string(),
            project: "ownerproject".to_string(),
            owner_uid: owner,
            owner_gid: group,
        },
    });
    assert_eq!(again.outcome, Outcome::Ok, "{again:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn session_storage_cleanup_removes_root_owned_inner_docker_storage_on_a_real_daemon() {
    let docker = HostDocker::new(None);
    if docker.image_arch().is_err() {
        eprintln!("SKIP broker_daemon: no Docker daemon answers on this machine");
        return;
    }
    let Some(test_image) = pick_image(&docker) else {
        eprintln!("SKIP broker_daemon: no test image is present on the daemon");
        return;
    };
    let scratch = scratch("storage");
    let root = scratch.0.clone();
    let data = root.join("data");
    let projects = root.join("projects");
    let session_id = "0123456789abcdef";
    let session_dir = data.join("sessions").join(session_id);
    std::fs::create_dir_all(session_dir.join("docker")).expect("session storage");
    std::fs::create_dir_all(&projects).expect("projects root");
    std::fs::write(session_dir.join("session.log"), "kept\n").expect("sibling file");
    let status = Command::new("docker")
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            "--user",
            "0:0",
            "--entrypoint",
            "sh",
            "-v",
        ])
        .arg(format!("{}:/cleanup", session_dir.display()))
        .arg(&test_image)
        .args([
            "-c",
            "mkdir -p /cleanup/docker/overlay && printf root > /cleanup/docker/overlay/root-file",
        ])
        .status()
        .expect("root helper runs");
    assert!(
        status.success(),
        "the root-owned storage fixture could not be made"
    );

    let config = Config {
        data_root: data,
        projects_root: projects,
        base_image: test_image,
        ..Config::default()
    };
    let settings = Settings::new(config, root.join("helper"));
    let broker = Broker::new(settings, Arc::new(docker));
    let reply = broker.handle(Request {
        id: 1,
        operation: Operation::RemoveSessionStorage {
            session_id: session_id.to_string(),
        },
    });
    assert_eq!(reply.outcome, Outcome::Ok, "{reply:?}");
    assert!(
        !session_dir.join("docker").exists(),
        "root-owned inner Docker storage survived the cleanup"
    );
    assert!(
        session_dir.join("session.log").is_file(),
        "the cleanup helper removed something beside the session's Docker storage"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn session_storage_measurement_counts_root_owned_inner_docker_storage_on_a_real_daemon() {
    let docker = HostDocker::new(None);
    if docker.image_arch().is_err() {
        eprintln!("SKIP broker_daemon: no Docker daemon answers on this machine");
        return;
    }
    let Some(test_image) = pick_image(&docker) else {
        eprintln!("SKIP broker_daemon: no test image is present on the daemon");
        return;
    };
    let has_du = Command::new("docker")
        .args(["run", "--rm", "--network", "none", "--entrypoint", "sh"])
        .arg(&test_image)
        .args(["-c", "command -v du"])
        .output()
        .expect("the du probe runs");
    if !has_du.status.success() {
        eprintln!("SKIP broker_daemon: the test image does not carry du");
        return;
    }
    let scratch = scratch("storage-measure");
    let root = scratch.0.clone();
    let data = root.join("data");
    let projects = root.join("projects");
    let session_id = "0123456789abcdef";
    let session_dir = data.join("sessions").join(session_id);
    std::fs::create_dir_all(session_dir.join("docker")).expect("session storage");
    std::fs::create_dir_all(&projects).expect("projects root");
    // Larger than the Docker tree, so counting it would cross the assertion's upper bound.
    std::fs::write(session_dir.join("session.log"), vec![0u8; 2 * 1024 * 1024])
        .expect("sibling file");
    let status = Command::new("docker")
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            "--user",
            "0:0",
            "--entrypoint",
            "sh",
            "-v",
        ])
        .arg(format!("{}:/cleanup", session_dir.display()))
        .arg(&test_image)
        .args([
            "-c",
            "mkdir -p /cleanup/docker/overlay && dd if=/dev/zero of=/cleanup/docker/overlay/root-file bs=1024 count=64 2>/dev/null",
        ])
        .status()
        .expect("root helper runs");
    assert!(
        status.success(),
        "the root-owned storage fixture could not be made"
    );

    let config = Config {
        data_root: data,
        projects_root: projects,
        base_image: test_image,
        ..Config::default()
    };
    let settings = Settings::new(config, root.join("helper"));
    let broker = Broker::new(settings, Arc::new(docker));
    let reply = broker.handle(Request {
        id: 1,
        operation: Operation::MeasureSessionStorage {
            session_id: session_id.to_string(),
        },
    });
    let Outcome::StorageSize { kib } = reply.outcome else {
        panic!("the measurement did not answer a storage size: {reply:?}");
    };
    assert!(
        kib >= 64,
        "the measurement left the 64 KiB root-owned Docker file out: {kib} KiB"
    );
    assert!(
        kib < 1024,
        "the measurement counted the 2 MiB sibling outside docker/: {kib} KiB"
    );
    let _ = std::fs::remove_dir_all(&root);
}
