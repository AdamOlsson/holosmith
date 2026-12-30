//! Project companions at the controller's session lifecycle, through the in-process fake broker and the fixture
//! project's `holosmith.toml`.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use holosmith_controller::backend::{Backends, BrokerBackend, SessionBackend, Step};
use holosmith_controller::broker_client::FakeBroker;
use holosmith_controller::config::Config;
use holosmith_controller::container::ContainerSettings;
use holosmith_controller::http::{self, AppState};
use holosmith_controller::session_host::companions::{
    CompanionCall, Companions, FakeCompanionRunner,
};
use holosmith_controller::state::sessions::{Session, Status};
use holosmith_core::broker_protocol::{Operation, Outcome};
use serde_json::Value;

mod support;
use support::{PATIENCE, Response, Served, TempDir, request, state_in};

const GRACE: Duration = Duration::from_millis(100);
const ORIGIN: &str = "http://localhost:8080";
const BODY: &str =
    r#"{"project":"companion-project","model":"claude-sonnet-4.5","thinking":"high"}"#;
const PROJECT: &str = "companion-project";

fn fixture_files(project: &Path) -> (PathBuf, PathBuf) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/companion-project");
    std::fs::create_dir_all(project.join("docker")).expect("project docker dir");
    std::fs::copy(root.join("holosmith.toml"), project.join("holosmith.toml"))
        .expect("project file");
    let helper = project
        .parent()
        .expect("projects root")
        .join("..")
        .join("holosmith");
    std::fs::create_dir_all(helper.parent().expect("helper parent")).expect("helper parent");
    std::fs::write(&helper, b"#!/bin/sh\nexit 0\n").expect("helper");
    let mut last = None;
    for name in ["Dockerfile", "db.Dockerfile", "cache.Dockerfile"] {
        let target = project.join("docker").join(name);
        std::fs::copy(root.join("docker").join(name), &target).expect("recipe");
        last = Some(target);
    }
    (helper, last.expect("recipes"))
}

fn fixture(label: &str) -> (TempDir, AppState, FakeBroker, PathBuf) {
    let dir = TempDir::new(label);
    let projects = dir.file("projects");
    let repo = projects.join(PROJECT);
    support::repository_on(&repo, "main");
    let helper = fixture_files(&repo).0;
    let data = dir.file("data");
    std::fs::create_dir_all(data.join("secrets")).expect("secrets");
    std::fs::write(data.join("secrets/keys.toml"), "").expect("keys");
    let config = Config {
        projects_root: projects.clone(),
        data_root: data.clone(),
        ..Config::default()
    };
    let fake = FakeBroker::new();
    let backend = BrokerBackend::for_test(ContainerSettings::of(&config), Arc::new(fake.clone()))
        .with_helper(helper);
    let mut state = state_in(&dir, config);
    state.backend = Backends::broker(backend);
    (dir, state, fake, repo)
}

async fn post_create(addr: SocketAddr, key: &str) -> Response {
    let text = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nIdempotency-Key: {key}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    request(addr, &text).await
}

async fn delete(addr: SocketAddr, id: &str) -> Response {
    let text = format!(
        "DELETE /api/sessions/{id} HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    request(addr, &text).await
}

fn created_id(response: &Response) -> String {
    assert_eq!(response.status, 202, "{}", response.body);
    let body: Value = serde_json::from_str(&response.body).expect("create JSON");
    body["id"].as_str().expect("id").to_string()
}

fn row(state: &AppState, id: &str) -> Option<Session> {
    state
        .database
        .lock()
        .expect("db")
        .sessions()
        .get(id)
        .expect("row reads")
}

async fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + PATIENCE;
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} did not happen within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn created_companions(operations: &[Operation]) -> Vec<String> {
    operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::CreateCompanion { companion, .. } => Some(companion.name.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_create_starts_every_companion_and_delete_removes_them() {
    let (_dir, state, fake, _repo) = fixture("companions-create");
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "companions-create").await);
    wait_for("the session settles idle", || {
        row(&state, &id).map(|row| row.status) == Some(Status::Idle)
    })
    .await;

    let operations = fake.operations();
    assert_eq!(
        created_companions(&operations),
        ["db", "cache"],
        "not every project companion was started: {operations:?}"
    );
    let created_at = operations
        .iter()
        .position(|operation| matches!(operation, Operation::CreateSession { .. }))
        .expect("CreateSession");
    let first_companion = operations
        .iter()
        .position(|operation| matches!(operation, Operation::CreateCompanion { .. }))
        .expect("CreateCompanion");
    let attached = operations
        .iter()
        .position(|operation| matches!(operation, Operation::AttachSession { .. }))
        .expect("AttachSession");
    assert!(
        created_at < first_companion && first_companion < attached,
        "companions did not start after the session container was created and before the agent attached: {operations:?}"
    );

    let accepted = delete(served.addr, &id).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    wait_for("the deleted row is gone", || row(&state, &id).is_none()).await;
    let operations = fake.operations();
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            Operation::RemoveCompanions { session_id } if session_id == &id
        )),
        "delete did not remove the companions: {operations:?}"
    );
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            Operation::RemoveSession { session_id } if session_id == &id
        )),
        "delete did not remove the session: {operations:?}"
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn stop_stops_companions_and_resume_restarts_them() {
    let (_dir, state, fake, _repo) = fixture("companions-stop-resume");
    let id = {
        let database = state.database.lock().expect("db");
        database
            .sessions()
            .create(
                &holosmith_controller::state::sessions::NewSession {
                    project: PROJECT.to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: None,
                    base_commit: None,
                },
                holosmith_controller::clock::unix_now(),
            )
            .expect("row")
            .id
    };
    let session = row(&state, &id).expect("row");
    let home = state
        .config
        .data_root
        .join("sessions")
        .join(&id)
        .join("pi-home");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(state.config.projects_root.join(".worktrees").join(&id))
        .expect("worktree");
    state.backend.stop(&session).await.expect("stop");
    let operations = fake.operations();
    assert!(operations.iter().any(|operation| matches!(
        operation,
        Operation::StopCompanions { session_id } if session_id == &id
    )));
    assert!(operations.iter().any(|operation| matches!(
        operation,
        Operation::StopSession { session_id } if session_id == &id
    )));

    // Resume re-enters the container step, which restarts every companion.
    fake.clear_operations();
    state
        .backend
        .resume(&session)
        .await
        .expect("the stopped session resumes");
    let operations = fake.operations();
    assert_eq!(created_companions(&operations), ["db", "cache"]);
}

#[tokio::test]
async fn a_clean_agent_exit_stops_every_companion() {
    let (_dir, state, fake, _repo) = fixture("companions-clean-exit");
    fake.attach_exit(0);
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "companions-clean-exit").await);
    wait_for("the clean exit settles the session stopped", || {
        row(&state, &id).is_some_and(|row| {
            row.status == Status::Stopped && row.status_reason.as_deref() == Some("pi_exit")
        })
    })
    .await;
    let operations = fake.operations();
    assert_eq!(created_companions(&operations), ["db", "cache"]);
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            Operation::StopCompanions { session_id } if session_id == &id
        )),
        "a clean agent exit left its companions running: {operations:?}"
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn an_unexpected_agent_exit_stops_every_companion() {
    let (_dir, state, fake, _repo) = fixture("companions-unexpected-exit");
    fake.attach_exit(7);
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "companions-unexpected-exit").await);
    wait_for("the unexpected exit settles the session error", || {
        row(&state, &id).is_some_and(|row| row.status == Status::Error)
    })
    .await;
    let failed = row(&state, &id).expect("row");
    assert!(
        failed
            .status_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("exited 7")),
        "the row does not carry the exit code: {failed:?}"
    );
    let operations = fake.operations();
    assert_eq!(created_companions(&operations), ["db", "cache"]);
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            Operation::StopCompanions { session_id } if session_id == &id
        )),
        "an unexpected agent exit left its companions running: {operations:?}"
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_companion_start_failure_refuses_the_create_and_rolls_everything_back() {
    let (dir, mut state, fake, repo) = fixture("companions-failure");
    let runner = FakeCompanionRunner::new();
    runner.fail_start("cache", "the image exited before its alias");
    let companions = Companions::new(Arc::new(runner.clone()), dir.file("projects"));
    let backend =
        BrokerBackend::for_test(ContainerSettings::of(&state.config), Arc::new(fake.clone()))
            .with_helper(repo.parent().expect("projects").join("../holosmith"))
            .with_companions(companions);
    state.backend = Backends::broker(backend);

    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "companions-failure").await);
    wait_for("the failed create settles error", || {
        row(&state, &id).map(|row| row.status) == Some(Status::Error)
    })
    .await;
    let failed = row(&state, &id).expect("row");
    let reason = failed.status_reason.unwrap_or_default();
    assert!(
        reason.contains("companion cache") && reason.contains("alias"),
        "the row does not name the companion that failed: {reason}"
    );
    let calls = runner.calls();
    assert_eq!(
        &calls[calls.len() - 2..],
        [
            CompanionCall::Start {
                session: id.clone(),
                companions: vec!["db".to_string(), "cache".to_string()],
            },
            CompanionCall::Remove {
                session: id.clone()
            },
        ],
        "the partial companions were not rolled back: {calls:?}"
    );
    assert!(
        !calls
            .iter()
            .filter(|call| **call
                == CompanionCall::Remove {
                    session: id.clone()
                })
            .collect::<Vec<_>>()
            .is_empty()
    );
    let operations = fake.operations();
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            Operation::RemoveSession { session_id } if session_id == &id
        )),
        "the session container created before the companion failure was not removed: {operations:?}"
    );
    assert!(
        operations
            .iter()
            .any(|operation| matches!(operation, Operation::RemoveNetwork { .. })),
        "the network step was not undone after the failed create: {operations:?}"
    );
    assert!(
        !dir.file("projects").join(".worktrees").join(&id).exists(),
        "the worktree of the refused session survived"
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_broker_companion_refusal_rolls_back_the_earlier_companion() {
    let (_dir, state, fake, repo) = fixture("companions-broker-refusal");
    fake.respond(
        Operation::CreateCompanion {
            session_id: "0123456789abcdef".to_string(),
            project: PROJECT.to_string(),
            companion: holosmith_core::broker_protocol::CompanionRequest {
                name: "cache".to_string(),
                dockerfile: "docker/cache.Dockerfile".to_string(),
                runtime: None,
                devices: Vec::new(),
                mounts: Vec::new(),
            },
        },
        Outcome::Refused {
            code: "docker_failed".to_string(),
            sentence: "the daemon refused cache".to_string(),
            fetch: None,
        },
    );
    let session = Session {
        id: "0123456789abcdef".to_string(),
        project: PROJECT.to_string(),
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
        created_at: 0,
        last_active_at: 0,
        stopped_at: None,
        usage_in: 0,
        usage_out: 0,
    };
    // Prepare the host paths the container step checks before talking to the broker.
    let home = state
        .config
        .data_root
        .join("sessions")
        .join(&session.id)
        .join("pi-home");
    std::fs::create_dir_all(&home).expect("home");
    let worktree = state
        .config
        .projects_root
        .join(".worktrees")
        .join(&session.id);
    std::fs::create_dir_all(&worktree).expect("worktree");
    let error = state
        .backend
        .provision(&session, Step::Container, None)
        .await
        .expect_err("the second companion was refused");
    assert!(
        error.to_string().contains("companion cache")
            && error.to_string().contains("refused cache"),
        "{error}"
    );
    let operations = fake.operations();
    assert_eq!(created_companions(&operations), ["db", "cache"]);
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            Operation::RemoveCompanions { session_id } if session_id == &session.id
        )),
        "the broker refusal did not roll the first companion back: {operations:?}"
    );
    assert!(
        operations.iter().any(|operation| matches!(
            operation,
            Operation::RemoveSession { session_id } if session_id == &session.id
        )),
        "the broker refusal did not remove the session container: {operations:?}"
    );
    let _ = repo;
}
