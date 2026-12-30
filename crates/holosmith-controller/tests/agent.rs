//! The controller's broker-backed session lifecycle, driven through the in-process fake broker.

use std::sync::Arc;
use std::time::Duration;

use holosmith_controller::backend::{
    BackendError, BrokerBackend, ProcessEnd, Provisioned, SessionBackend, Step,
};
use holosmith_controller::broker_client::FakeBroker;
use holosmith_controller::config::LinearMcp;
use holosmith_controller::container::{ContainerSettings, Limits};
use holosmith_controller::state::sessions::{Session, Status};

const ID: &str = "0123456789abcdef";

struct Fixture {
    root: std::path::PathBuf,
    fake: FakeBroker,
    backend: BrokerBackend,
    session: Session,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn session(id: &str) -> Session {
    Session {
        id: id.to_string(),
        project: "holosmith".to_string(),
        model: "claude-sonnet-4.5".to_string(),
        thinking: "high".to_string(),
        worktree: String::new(),
        base_commit: None,
        status: Status::Starting,
        status_reason: None,
        status_fetch: None,
        device_notice: None,
        client_key: None,
        network: false,
        created_at: 1_760_000_000,
        last_active_at: 1_760_000_000,
        stopped_at: None,
        usage_in: 0,
        usage_out: 0,
    }
}

fn fixture(label: &str) -> Fixture {
    fixture_with(label, false, LinearMcp::Off)
}

fn fixture_with(label: &str, network: bool, mcp: LinearMcp) -> Fixture {
    fixture_agent(
        label,
        network,
        mcp,
        holosmith_controller::config::Agent::default(),
    )
}

fn fixture_agent(
    label: &str,
    network: bool,
    mcp: LinearMcp,
    agent_config: holosmith_controller::config::Agent,
) -> Fixture {
    let root = std::env::temp_dir().join(format!(
        "holosmith-controller-agent-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let projects = root.join("projects");
    let data = root.join("data");
    let helper = root.join("holosmith");
    let repo = projects.join("holosmith");
    std::fs::create_dir_all(repo.join(".git/hooks")).expect("repo");
    std::fs::write(repo.join(".git/config"), "").expect("config");
    for args in [
        vec!["init", "--quiet", "-b", "main", "."],
        vec![
            "-c",
            "user.name=verify",
            "-c",
            "user.email=verify@example",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "initial",
        ],
    ] {
        let output = std::process::Command::new("git")
            .args(&args)
            .current_dir(&repo)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    std::fs::write(&helper, b"#!/bin/sh\nexit 0\n").expect("helper");
    std::fs::create_dir_all(data.join("secrets")).expect("secrets");
    std::fs::write(data.join("secrets/keys.toml"), "").expect("keys");
    let home = data.join("sessions").join(ID).join("pi-home");
    let worktree = projects.join(".worktrees").join(ID);
    std::fs::create_dir_all(&home).expect("home exists");
    std::fs::create_dir_all(&worktree).expect("worktree exists");
    let fake = FakeBroker::new();
    let settings = ContainerSettings {
        projects_root: projects.clone(),
        data_root: data,
        image: "holosmith-base:test".to_string(),
        limits: Limits::default(),
        mcp,
        agent_config,
    };
    let backend =
        BrokerBackend::for_test(settings, Arc::new(fake.clone())).with_helper(helper.clone());
    Fixture {
        root,
        fake,
        backend,
        session: {
            let mut session = session(ID);
            session.network = network;
            session
        },
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("a runtime is buildable")
}

async fn provision_session(backend: &BrokerBackend, session: &Session) {
    for step in [Step::Worktree, Step::Network, Step::Container, Step::Pi] {
        backend
            .provision(session, step, None)
            .await
            .unwrap_or_else(|error| panic!("the {step} step works: {error}"));
    }
}

#[test]
fn a_broker_backend_provisions_a_session_and_attaches_its_terminal() {
    let fixture = fixture("provision");
    let runtime = runtime();
    runtime.block_on(async {
        provision_session(&fixture.backend, &fixture.session).await;
        let terminal = fixture
            .backend
            .terminal(&fixture.session)
            .await
            .expect("the attached session has a terminal");
        let mut output = terminal.subscribe();
        terminal
            .write(b"typed")
            .await
            .expect("the stream takes input");
        let echoed = tokio::time::timeout(Duration::from_secs(2), output.recv())
            .await
            .expect("the terminal answers within the bound")
            .expect("a chunk");
        match echoed {
            holosmith_controller::agent::Output::Bytes { bytes, .. } => {
                assert!(
                    bytes.windows(5).any(|window| window == b"typed"),
                    "the pane's bytes did not return through the broker stream: {bytes:?}"
                );
            }
            other => panic!("expected echoed terminal bytes, got {other:?}"),
        }
        terminal
            .resize(holosmith_controller::agent::Grid {
                cols: 100,
                rows: 30,
            })
            .await
            .expect("the stream takes resize");
        tokio::time::sleep(Duration::from_millis(20)).await;
        let inputs = fixture.fake.inputs();
        assert!(
            inputs.iter().any(|bytes| bytes.ends_with(b"typed")),
            "the typed bytes did not reach the broker stream: {inputs:?}"
        );
        assert!(
            inputs.iter().any(|bytes| {
                bytes.len() == holosmith_controller::pty::HEADER + 4
                    && bytes[0] == holosmith_controller::pty::TAG_RESIZE
                    && bytes[5..] == [0, 30, 0, 100]
            }),
            "the resize frame did not reach the broker stream: {inputs:?}"
        );
    });
    let operations = fixture.fake.operations();
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::EnsureNetwork { .. }
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::SessionImage { .. }
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::CreateSession { .. }
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::AttachSession { .. }
    )));
    let _ = fixture.root;
}

#[test]
fn the_network_step_attaches_proxies_through_the_broker() {
    let fixture = fixture_with("proxies", true, LinearMcp::Write);
    let runtime = runtime();
    runtime.block_on(async {
        fixture
            .backend
            .provision(
                &fixture.session,
                holosmith_controller::backend::Step::Network,
                None,
            )
            .await
            .expect("the network step works");
    });
    let operations = fixture.fake.operations();
    for proxy in [
        holosmith_core::broker_protocol::ProxyKind::Egress,
        holosmith_core::broker_protocol::ProxyKind::Key,
        holosmith_core::broker_protocol::ProxyKind::Mcp,
        holosmith_core::broker_protocol::ProxyKind::Pinned,
    ] {
        assert!(
            operations.iter().any(|operation| matches!(
                operation,
                holosmith_core::broker_protocol::Operation::AttachProxy { proxy: p, .. } if *p == proxy
            )),
            "the {proxy:?} proxy was not attached through the broker: {operations:?}"
        );
    }
    let _ = fixture.root;
}

#[test]
fn a_disabled_network_and_mcp_detach_their_proxies_through_the_broker() {
    let fixture = fixture_with("detach-proxies", false, LinearMcp::Off);
    let runtime = runtime();
    runtime.block_on(async {
        fixture
            .backend
            .provision(
                &fixture.session,
                holosmith_controller::backend::Step::Network,
                None,
            )
            .await
            .expect("the network step works");
    });
    let operations = fixture.fake.operations();
    for proxy in [
        holosmith_core::broker_protocol::ProxyKind::Egress,
        holosmith_core::broker_protocol::ProxyKind::Mcp,
    ] {
        assert!(
            operations.iter().any(|operation| matches!(
                operation,
                holosmith_core::broker_protocol::Operation::DetachProxy { proxy: p, .. } if *p == proxy
            )),
            "the {proxy:?} proxy was not detached through the broker: {operations:?}"
        );
    }
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            holosmith_core::broker_protocol::Operation::AttachProxy { proxy: p, .. }
                if *p == holosmith_core::broker_protocol::ProxyKind::Pinned
        )),
        "the pinned-source proxy was not attached to the network-off session: {operations:?}"
    );
    let _ = fixture.root;
}

#[test]
fn an_exit_from_the_broker_stream_reaches_the_watcher() {
    let fixture = fixture("exit");
    fixture.fake.attach_exit(7);
    let runtime = runtime();
    let _ = fixture.root;
    runtime.block_on(async {
        provision_session(&fixture.backend, &fixture.session).await;
        let watcher = fixture
            .backend
            .supervise(&fixture.session)
            .await
            .expect("a watcher");
        let end = tokio::time::timeout(Duration::from_secs(2), watcher.wait())
            .await
            .expect("the exit is reported");
        assert!(
            matches!(end, ProcessEnd::Exited { code: 7, .. }),
            "the broker stream's exit code was not reported: {end:?}"
        );
    });
}

#[test]
fn a_broker_refusal_fails_the_step_that_asked() {
    let fixture = fixture("refusal");
    fixture.fake.respond(
        holosmith_core::broker_protocol::Operation::SessionImage {
            project: "holosmith".to_string(),
        },
        holosmith_core::broker_protocol::Outcome::Refused {
            code: "mount_missing".to_string(),
            sentence: "the worktree is not there".to_string(),
            fetch: None,
        },
    );
    let runtime = runtime();
    let _ = fixture.root;
    runtime.block_on(async {
        let error = fixture
            .backend
            .provision(&fixture.session, Step::Container, None)
            .await
            .expect_err("the broker refused the session image");
        let BackendError::Failed { reason, .. } = error else {
            panic!("the refusal is not a failed step: {error:?}");
        };
        assert!(reason.contains("the container step"), "{reason}");
        assert!(reason.contains("the worktree is not there"), "{reason}");
    });
}

#[test]
fn stop_and_delete_go_through_the_broker() {
    let fixture = fixture("stop-delete");
    let runtime = runtime();
    let _ = fixture.root;
    runtime.block_on(async {
        fixture.backend.stop(&fixture.session).await.expect("stop");
        fixture
            .backend
            .delete(&fixture.session)
            .await
            .expect("delete");
    });
    let operations = fixture.fake.operations();
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::StopSession { .. }
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::RemoveSession { .. }
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::RemoveSessionStorage { .. }
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::RemoveNetwork { .. }
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        holosmith_core::broker_protocol::Operation::AdoptWorktree { .. }
    )));
}

#[test]
fn configured_host_resource_dirs_reach_the_broker_and_have_mount_targets() {
    let agent = holosmith_controller::config::Agent {
        skill_dirs: vec![std::path::PathBuf::from("/host/skills")],
        prompt_dirs: vec![std::path::PathBuf::from("/host/prompts")],
        ..holosmith_controller::config::Agent::default()
    };
    let fixture = fixture_agent("resources", false, LinearMcp::Off, agent);
    let runtime = runtime();
    runtime.block_on(async {
        provision_session(&fixture.backend, &fixture.session).await;
    });
    let operations = fixture.fake.operations();
    let request = operations
        .iter()
        .find_map(|operation| match operation {
            holosmith_core::broker_protocol::Operation::CreateSession { session } => Some(session),
            _ => None,
        })
        .expect("CreateSession request");
    assert_eq!(
        request.resources,
        holosmith_core::container::configured_resources(
            &[std::path::PathBuf::from("/host/skills")],
            &[std::path::PathBuf::from("/host/prompts")],
        )
    );
    let home = fixture
        .root
        .join("data")
        .join("sessions")
        .join(ID)
        .join("pi-home");
    assert!(home.join("resources/skills/0").is_dir());
    assert!(home.join("resources/prompts/0").is_dir());
    assert!(
        !home.join("skills").exists(),
        "the controller wrote a built-in skills tree"
    );
}

#[test]
fn a_projects_session_runtime_and_devices_reach_the_broker_request() {
    let fixture = fixture("project-runtime");
    std::fs::write(
        fixture.root.join("projects/holosmith/holosmith.toml"),
        "name = \"holosmith\"\ndockerfile = \"docker/Dockerfile\"\n\n[session]\nruntime = \"sysbox\"\ndevices = [\"esp32\"]\n",
    )
    .expect("project file");
    let runtime = runtime();
    runtime.block_on(async {
        provision_session(&fixture.backend, &fixture.session).await;
    });
    let operations = fixture.fake.operations();
    let request = operations
        .iter()
        .find_map(|operation| match operation {
            holosmith_core::broker_protocol::Operation::CreateSession { session } => Some(session),
            _ => None,
        })
        .expect("CreateSession request");
    assert_eq!(request.runtime.as_deref(), Some("sysbox"));
    assert_eq!(request.devices, ["esp32"]);
}

#[test]
fn session_instructions_and_docs_describe_the_sysbox_inner_daemon_and_recipe() {
    let instructions = holosmith_controller::agent::INSTRUCTIONS;
    for needle in [
        "inner Docker daemon",
        "no host Docker socket",
        "no `ssh`",
        "docker info",
        "scripts/verify.sh",
        "Docker Engine",
        "ENTRYPOINT",
        "pinned-source proxy",
        "pinned-proxy",
        "The image build has Internet",
        "no general Internet",
        "Logical runtime and device names must start with a lowercase letter",
        "an uppercase name such as `ESP32_0` makes",
        "$PI_CODING_AGENT_DIR/resources/skills/<index>",
        "$PI_CODING_AGENT_DIR/resources/prompts/<index>",
        "<source>/<skill-name>/SKILL.md",
        "scripts/gate-quick.sh <test-binary>...",
        "`--list`",
        "`--lib-only`",
        "scratch",
        "`/tmp/hs-lanes/<lane>`",
        "manifest.json",
    ] {
        assert!(
            instructions.contains(needle),
            "prompts/session.md does not carry {needle}: {instructions}"
        );
    }
    assert!(
        !instructions.contains("There is **no Docker daemon** here"),
        "prompts/session.md still tells a session it has no Docker daemon: {instructions}"
    );
    assert!(
        !instructions.contains("host/checkout spelling")
            && !instructions.contains("docker compose --profile workspace"),
        "prompts/session.md still says full verification belongs to the host checkout: {instructions}"
    );
    assert!(
        !instructions.contains(
            "The image build has the sources it pins through the machine's pinned-source proxy"
        ),
        "prompts/session.md still says the host image build reaches pinned sources through a pin file proxy: {instructions}"
    );
    let append = holosmith_controller::agent::APPEND_SYSTEM;
    assert!(
        append.contains("User Guidelines"),
        "prompts/APPEND_SYSTEM.md does not carry the global guidelines: {append}"
    );
    for needle in [
        "compact result envelope",
        "`status`",
        "`final`",
        "`artifact`",
        "`runId`",
        "`usage`",
        "`verbose`",
        "`outputs/`",
        "`transcripts/`",
        "`manifest.json`",
        "leaf-reviewer skill variants",
        "re-inject",
    ] {
        assert!(
            append.contains(needle),
            "prompts/APPEND_SYSTEM.md does not carry {needle}: {append}"
        );
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let agents = std::fs::read_to_string(root.join("AGENTS.md")).expect("AGENTS.md");
    for needle in [
        "$PI_CODING_AGENT_DIR/resources/",
        "scripts/gate-quick.sh <test-binary>...",
        "compact envelope",
        "`runId`",
        "leaf-reviewer skill variant",
        "`outputs/` separate from `transcripts/`",
        "`manifest.json`",
        "`/tmp/hs-lanes/<lane>`",
    ] {
        assert!(
            agents.contains(needle),
            "AGENTS.md does not carry {needle}: {agents}"
        );
    }

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "prompts/session.md",
        "AGENTS.md",
        "docs/architecture.md",
        "docs/gate.md",
        "docs/config.md",
        "docs/project-file.md",
        "docs/requirements.md",
        "docs/troubleshooting.md",
    ] {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|error| panic!("{file} is readable from {}: {error}", root.display()));
        assert!(
            text.contains("Sysbox"),
            "{file} does not describe the Sysbox session boundary"
        );
        for stale in [
            "A session's container carries no Docker daemon",
            "There is **no Docker daemon** here",
        ] {
            assert!(
                !text.contains(stale),
                "{file} still carries the stale claim {stale:?}"
            );
        }
    }
}

#[test]
fn container_step_reports_the_logical_devices_the_broker_could_not_attach() {
    let fixture = fixture("device-notice");
    fixture
        .fake
        .unattached_devices_on_next_create(&["esp32", "camera"]);
    let runtime = runtime();
    let _ = fixture.root;
    runtime.block_on(async {
        for step in [Step::Worktree, Step::Network] {
            fixture
                .backend
                .provision(&fixture.session, step, None)
                .await
                .unwrap_or_else(|error| panic!("the {step} step works: {error}"));
        }
        let provisioned = fixture
            .backend
            .provision(&fixture.session, Step::Container, None)
            .await
            .expect("the container step works");
        assert_eq!(
            provisioned,
            Provisioned::DeviceNotice {
                unattached_devices: vec!["esp32".to_string(), "camera".to_string()],
            }
        );
    });
}

#[test]
fn container_step_without_unattached_devices_reports_nothing() {
    let fixture = fixture("device-notice-none");
    let runtime = runtime();
    let _ = fixture.root;
    runtime.block_on(async {
        for step in [Step::Worktree, Step::Network] {
            fixture
                .backend
                .provision(&fixture.session, step, None)
                .await
                .unwrap_or_else(|error| panic!("the {step} step works: {error}"));
        }
        let provisioned = fixture
            .backend
            .provision(&fixture.session, Step::Container, None)
            .await
            .expect("the container step works");
        assert_eq!(provisioned, Provisioned::Nothing);
    });
}
