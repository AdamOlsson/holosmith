//! Broker Retrospective semantics through the in-memory fake Docker adapter.

use std::path::PathBuf;
use std::sync::Arc;

use holosmith_broker::docker::{Docker, DockerCall, FakeDocker};
use holosmith_broker::{Broker, Settings};
use holosmith_core::broker_protocol::{Operation, Outcome, Reply, Request};
use holosmith_core::config::Config;
use holosmith_core::retrospect as shared;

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
            "holosmith-broker-retrospect-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let projects = root.join("projects");
        std::fs::create_dir_all(projects.join("holosmith")).expect("checkout");
        std::fs::create_dir_all(data.join("archive/holosmith")).expect("archive");
        std::fs::create_dir_all(data.join("retrospect/run/out")).expect("out staging");
        std::fs::create_dir_all(data.join("retrospect/run/reports")).expect("reports staging");
        std::fs::create_dir_all(data.join("secrets")).expect("secrets");
        std::fs::write(data.join("secrets/keys.toml"), "").expect("keys file");
        let helper = root.join("holosmith");
        std::fs::write(&helper, b"#!/bin/sh\nexit 0\n").expect("helper");
        std::fs::write(root.join("config.toml"), "").expect("config file");
        let config = Config {
            data_root: data,
            projects_root: projects,
            base_image: "holosmith-base:test".to_string(),
            ..Config::default()
        };
        let settings = Settings::new(config, helper);
        let fake = FakeDocker::new();
        fake.insert_image("holosmith-base:test");
        fake.insert_container("key-proxy", true);
        let broker = Broker::new(settings.clone(), Arc::new(fake.clone()));
        Self {
            root,
            settings,
            fake,
            broker,
        }
    }

    fn request(&self, operation: Operation) -> Reply {
        self.broker.handle(Request { id: 1, operation })
    }

    fn refused(&self, operation: Operation) -> (String, String) {
        match self.request(operation).outcome {
            Outcome::Refused { code, sentence, .. } => (code, sentence),
            other => panic!("expected refusal, got {other:?}"),
        }
    }
}

fn flag_values(arguments: &[String], flag: &str) -> Vec<String> {
    arguments
        .windows(2)
        .filter(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
        .collect()
}

fn flag_value(arguments: &[String], flag: &str) -> Option<String> {
    arguments
        .windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}

#[test]
fn a_run_creates_an_internal_network_attaches_key_proxy_runs_and_cleans_up() {
    let machine = Machine::new("happy");
    machine.fake.set_oneshot_code(0);
    machine.fake.set_oneshot_output("done\n");
    let reply = machine.request(Operation::RunRetrospect);
    assert_eq!(
        reply.outcome,
        Outcome::Retrospect {
            exit_code: 0,
            diagnostics: "done\n".to_string(),
        }
    );
    let calls = machine.fake.calls();
    assert!(
        calls.iter().any(|call| matches!(
            call,
            DockerCall::CreateNetwork { name, internal: true } if name == shared::NETWORK_NAME
        )),
        "{calls:?}"
    );
    assert!(
        calls.iter().any(|call| matches!(
            call,
            DockerCall::JoinNetwork { network, container, alias }
                if network == shared::NETWORK_NAME && container == "key-proxy" && alias == "key-proxy"
        )),
        "{calls:?}"
    );
    let arguments = machine.fake.run_oneshot_args().expect("run_oneshot called");
    assert_eq!(arguments[0], "run");
    assert_eq!(arguments[1], "--rm");
    assert_eq!(arguments[2], "--init");
    assert_eq!(
        flag_value(&arguments, "--name").as_deref(),
        Some("retrospect")
    );
    assert_eq!(
        flag_value(&arguments, "--network").as_deref(),
        Some("retrospect-network")
    );
    assert_eq!(flag_value(&arguments, "--cap-drop").as_deref(), Some("ALL"));
    assert_eq!(
        flag_value(&arguments, "--security-opt").as_deref(),
        Some("no-new-privileges")
    );
    assert_eq!(flag_value(&arguments, "--workdir").as_deref(), Some("/out"));
    let env = flag_values(&arguments, "--env");
    assert_eq!(
        env,
        [
            "PI_CODING_AGENT_DIR=/out/pi-home",
            "PI_OFFLINE=1",
            "PI_SKIP_VERSION_CHECK=1",
            "PI_TELEMETRY=0",
        ]
    );
    let mounts = flag_values(&arguments, "-v");
    assert_eq!(mounts.len(), 4, "{mounts:?}");
    assert!(mounts[0].ends_with(":/holosmith:ro"), "{mounts:?}");
    assert!(mounts[1].ends_with(":/archive/holosmith:ro"), "{mounts:?}");
    assert!(mounts[2].ends_with(":/retrospect:ro"), "{mounts:?}");
    assert!(mounts[3].ends_with(":/out"), "{mounts:?}");
    let image_at = arguments
        .iter()
        .position(|word| word == "holosmith-base:test")
        .expect("base image");
    assert_eq!(arguments[image_at + 1], "pi");
    assert_eq!(
        arguments.last().map(String::as_str),
        Some("@/out/PROMPT.md")
    );
    // Cleanup after the run left no fixed-name container or network.
    assert!(!machine.fake.container_exists(shared::CONTAINER_NAME));
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
    // No host socket, secrets path, proxy or privileged flag ever reached the vector.
    let joined = arguments.join("\n");
    for forbidden in [
        "docker.sock",
        "/secrets",
        "--privileged",
        "--cap-add",
        "--device",
        "HTTPS_PROXY",
    ] {
        assert!(!joined.contains(forbidden), "{forbidden} in {joined}");
    }
}

#[test]
fn a_non_zero_exit_still_cleans_up_and_returns_the_exit_code() {
    let machine = Machine::new("nonzero");
    machine.fake.set_oneshot_code(7);
    machine.fake.set_oneshot_output("last failure\n");
    assert_eq!(
        machine.request(Operation::RunRetrospect).outcome,
        Outcome::Retrospect {
            exit_code: 7,
            diagnostics: "last failure\n".to_string(),
        }
    );
    assert!(!machine.fake.container_exists(shared::CONTAINER_NAME));
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
}

#[test]
fn a_timeout_refuses_with_a_stable_code_and_cleans_up() {
    let machine = Machine::new("timeout");
    machine.fake.set_oneshot_timeout(true);
    let (code, sentence) = machine.refused(Operation::RunRetrospect);
    assert_eq!(code, "retrospect_timeout");
    assert!(sentence.contains("Retrospective"), "{sentence}");
    assert!(!machine.fake.container_exists(shared::CONTAINER_NAME));
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
}

#[test]
fn a_docker_error_from_the_run_cleans_up_and_refuses_docker_failed() {
    let machine = Machine::new("docker-error");
    machine.fake.fail_next_oneshot("daemon went away");
    let (code, _) = machine.refused(Operation::RunRetrospect);
    assert_eq!(code, "docker_failed");
    assert!(!machine.fake.container_exists(shared::CONTAINER_NAME));
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
}

#[test]
fn missing_checkout_archive_or_staging_is_refused_with_the_named_code() {
    let machine = Machine::new("missing-checkout");
    std::fs::remove_dir(machine.settings.config.projects_root.join("holosmith"))
        .expect("remove checkout");
    let (code, sentence) = machine.refused(Operation::RunRetrospect);
    assert_eq!(code, "retrospect_checkout_missing");
    assert!(sentence.contains("holosmith"), "{sentence}");

    let machine = Machine::new("missing-archive");
    std::fs::remove_dir(shared::corpus_root(&machine.settings.config.data_root))
        .expect("remove archive");
    let (code, _) = machine.refused(Operation::RunRetrospect);
    assert_eq!(code, "retrospect_archive_missing");

    let machine = Machine::new("missing-staging");
    std::fs::remove_dir(shared::out_dir(&machine.settings.config.data_root))
        .expect("remove out staging");
    let (code, sentence) = machine.refused(Operation::RunRetrospect);
    assert_eq!(code, "mount_missing");
    assert!(sentence.contains("staging"), "{sentence}");
}

#[test]
fn a_symlink_escape_from_the_checkout_is_refused() {
    let machine = Machine::new("symlink");
    let outside = machine.root.join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    let repo = machine.settings.config.projects_root.join("holosmith");
    std::fs::remove_dir(&repo).expect("remove repo");
    std::os::unix::fs::symlink(&outside, &repo).expect("symlink");
    let (code, _) = machine.refused(Operation::RunRetrospect);
    assert_eq!(code, "mount_not_allowed");
}

#[test]
fn stopped_key_proxy_is_proxy_unavailable() {
    let stopped = Machine::new("stopped-key-proxy");
    stopped.fake.insert_container("key-proxy", false);
    let (code, sentence) = stopped.refused(Operation::RunRetrospect);
    assert_eq!(code, "proxy_unavailable");
    assert!(sentence.contains("key proxy"), "{sentence}");
    assert!(sentence.contains("key-proxy"), "{sentence}");
}

#[test]
fn a_missing_configured_base_image_is_refused_without_building_another() {
    let mut machine = Machine::new("missing-image");
    machine.settings.config.base_image = "hand-built:local".to_string();
    machine.broker = Broker::new(machine.settings.clone(), Arc::new(machine.fake.clone()));
    let (code, sentence) = machine.refused(Operation::RunRetrospect);
    assert_eq!(code, "image_missing");
    assert_eq!(
        sentence,
        "the image hand-built:local is not on this machine and could not be built, so the Retrospective has no base image to run"
    );
    assert!(
        !machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::BuildImage { .. })),
        "a custom base_image must not silently build the embedded base"
    );
}

#[test]
fn cleanup_removes_stale_container_and_network_detaches_key_proxy_and_is_idempotent() {
    let machine = Machine::new("cleanup");
    machine.fake.insert_container(shared::CONTAINER_NAME, true);
    machine.fake.insert_network(shared::NETWORK_NAME, true);
    machine
        .fake
        .join_network(shared::NETWORK_NAME, "key-proxy", "key-proxy")
        .expect("join");
    assert_eq!(
        machine.request(Operation::CleanupRetrospect).outcome,
        Outcome::Ok
    );
    assert!(!machine.fake.container_exists(shared::CONTAINER_NAME));
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
    let calls = machine.fake.calls();
    assert!(
        calls.iter().any(|call| matches!(
            call,
            DockerCall::LeaveNetwork { network, container }
                if network == shared::NETWORK_NAME && container == "key-proxy"
        )),
        "{calls:?}"
    );
    // A second cleanup over absent resources is still Ok.
    assert_eq!(
        machine.request(Operation::CleanupRetrospect).outcome,
        Outcome::Ok
    );
}

#[test]
fn the_arguments_never_name_the_secrets_path_socket_or_a_real_provider_key() {
    let machine = Machine::new("secrets");
    machine.fake.set_oneshot_code(0);
    let store = holosmith_proxy::key::Store::new(
        machine.settings.config.data_root.join("secrets/keys.toml"),
    );
    store
        .set_provider("opencode-go", "real-provider-key-value")
        .expect("store key");
    let _ = machine.request(Operation::RunRetrospect);
    let arguments = machine.fake.run_oneshot_args().expect("run args");
    let joined = arguments.join("\n");
    let secrets = store.load().expect("secrets");
    assert!(
        !holosmith_proxy::key::contains_real_key(&secrets, &joined),
        "a real provider key reached the container: {joined}"
    );
    let keys = machine.settings.config.data_root.join("secrets/keys.toml");
    assert!(
        !joined.contains(&keys.display().to_string()),
        "secrets keys path reached the container: {joined}"
    );
    assert!(
        !joined.contains("docker.sock"),
        "the host docker socket reached the container: {joined}"
    );
}

#[test]
fn a_missing_embedded_base_image_is_built_under_the_existing_build_path_then_run() {
    let mut machine = Machine::new("embedded-base");
    let embedded = holosmith_core::version::base_image();
    machine.settings.config.base_image = embedded.clone();
    machine.broker = Broker::new(machine.settings.clone(), Arc::new(machine.fake.clone()));
    machine.fake.set_oneshot_code(0);
    let outcome = machine.request(Operation::RunRetrospect).outcome;
    assert!(
        matches!(outcome, Outcome::Retrospect { exit_code: 0, .. }),
        "{outcome:?}"
    );
    assert!(
        machine
            .fake
            .calls()
            .iter()
            .any(|call| matches!(call, DockerCall::BuildImage { tag, .. } if *tag == embedded)),
        "the embedded base image was not built"
    );
    assert!(machine.fake.image_exists(&embedded));
    let arguments = machine.fake.run_oneshot_args().expect("run args");
    assert!(arguments.contains(&embedded));
}

#[test]
fn a_failed_cleanup_is_refused_and_the_next_cleanup_retries_every_resource() {
    let machine = Machine::new("cleanup-retry");
    machine.fake.insert_container(shared::CONTAINER_NAME, true);
    machine.fake.insert_network(shared::NETWORK_NAME, true);
    machine
        .fake
        .join_network(shared::NETWORK_NAME, "key-proxy", "key-proxy")
        .expect("join");
    machine
        .fake
        .fail_next("the daemon refused to remove the Retrospective container");

    let (code, sentence) = machine.refused(Operation::CleanupRetrospect);
    assert_eq!(code, "docker_failed");
    assert!(sentence.contains("container"), "{sentence}");
    // The failed removal did not skip the detach or the network removal.
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
    assert!(machine.fake.container_exists(shared::CONTAINER_NAME));

    // Boot cleanup retries the leaked container once the daemon answers.
    assert_eq!(
        machine.request(Operation::CleanupRetrospect).outcome,
        Outcome::Ok
    );
    assert!(!machine.fake.container_exists(shared::CONTAINER_NAME));
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
}

#[test]
fn a_prelaunch_cleanup_failure_is_best_effort_and_does_not_block_the_run() {
    let machine = Machine::new("prelaunch-cleanup");
    machine.fake.insert_container(shared::CONTAINER_NAME, true);
    machine
        .fake
        .fail_next_remove("the daemon refused to remove the stale container");
    machine.fake.set_oneshot_code(0);
    let reply = machine.request(Operation::RunRetrospect);
    assert!(
        matches!(reply.outcome, Outcome::Retrospect { exit_code: 0, .. }),
        "{:?}",
        reply.outcome
    );
    // The post-run cleanup removed what the failed best-effort pre-launch cleanup left behind.
    assert!(!machine.fake.container_exists(shared::CONTAINER_NAME));
    assert!(!machine.fake.network_exists(shared::NETWORK_NAME));
}
