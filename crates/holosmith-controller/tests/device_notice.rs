//! The session device notice over the real controller: a new create records it, reads expose it, an
//! acknowledgement clears it, and non-create origins never record it.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;
use holosmith_controller::backend::{Backends, BrokerBackend};
use holosmith_controller::broker_client::FakeBroker;
use holosmith_controller::config::Config;
use holosmith_controller::container::ContainerSettings;
use holosmith_controller::http::error::{BAD_ORIGIN, NOT_FOUND};
use holosmith_controller::http::{self, App, AppState, Guards, RouteKind};
use holosmith_controller::state::sessions::state::Trigger;
use holosmith_controller::state::sessions::{Session, Status};
use holosmith_core::broker_protocol::Operation;
use serde_json::Value;

mod support;
use support::{PATIENCE, Response, Served, TempDir, fetch, repository_on, request, state_in};

const GRACE: Duration = Duration::from_millis(100);
const ORIGIN: &str = "http://localhost:8080";
const BODY: &str = r#"{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}"#;
const ACK_PATH: &str = "/api/sessions/{id}/device-notice/ack";

struct Fixture {
    _dir: TempDir,
    state: AppState,
    fake: FakeBroker,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let dir = TempDir::new(&format!("device-notice-{label}"));
        let projects = dir.file("projects");
        repository_on(&projects.join("holosmith"), "main");
        let data = dir.file("data");
        std::fs::create_dir_all(data.join("secrets")).expect("secrets");
        std::fs::write(data.join("secrets/keys.toml"), "").expect("keys");
        let helper = dir.file("holosmith");
        std::fs::write(&helper, b"#!/bin/sh\nexit 0\n").expect("helper");
        let config = Config {
            projects_root: projects,
            data_root: data,
            ..Config::default()
        };
        let fake = FakeBroker::new();
        let backend =
            BrokerBackend::for_test(ContainerSettings::of(&config), Arc::new(fake.clone()))
                .with_helper(helper);
        let mut state = state_in(&dir, config);
        state.backend = Backends::broker(backend);
        Self {
            _dir: dir,
            state,
            fake,
        }
    }
}

async fn post_create(addr: SocketAddr, key: &str) -> Response {
    let text = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\n\
         Idempotency-Key: {key}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    request(addr, &text).await
}

async fn post_resume(addr: SocketAddr, id: &str) -> Response {
    let text = format!(
        "POST /api/sessions/{id}/resume HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    request(addr, &text).await
}

async fn post_ack(addr: SocketAddr, id: &str) -> Response {
    let text = format!(
        "POST /api/sessions/{id}/device-notice/ack HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    request(addr, &text).await
}

async fn post_ack_without_origin(addr: SocketAddr, id: &str) -> Response {
    let text = format!(
        "POST /api/sessions/{id}/device-notice/ack HTTP/1.1\r\nHost: 127.0.0.1\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    request(addr, &text).await
}

async fn post_repair(addr: SocketAddr, key: &str) -> Response {
    let body = "{}";
    let text = format!(
        "POST /api/update/repair HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\n\
         Idempotency-Key: {key}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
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

async fn wait_idle(state: &AppState, id: &str) {
    wait_for("the session settles idle", || {
        row(state, id).map(|row| row.status) == Some(Status::Idle)
    })
    .await;
}

fn assert_envelope(response: &Response, status: u16, code: &str) {
    assert_eq!(response.status, status, "{}", response.body);
    assert_eq!(
        response.header("content-type"),
        Some("application/json"),
        "{}",
        response.body
    );
    let body: Value = serde_json::from_str(&response.body).expect("an envelope is JSON");
    assert_eq!(body["code"], code, "{}", response.body);
}

async fn get_session(addr: SocketAddr, id: &str) -> Value {
    let response = fetch(addr, &format!("/api/sessions/{id}")).await;
    assert_eq!(response.status, 200, "{}", response.body);
    serde_json::from_str(&response.body).expect("session JSON")
}

#[tokio::test]
async fn new_create_records_notice_exposed_on_get_and_list_and_ack_clears() {
    let fixture = Fixture::new("create");
    let app = App::new(
        http::router(fixture.state.clone()),
        Guards::from_config(&Config::default()),
    );
    let ack_route = app
        .manifest()
        .iter()
        .find(|entry| entry.path == ACK_PATH && entry.method == Method::POST)
        .expect("the ack route is registered");
    assert_eq!(ack_route.kind, RouteKind::Mutating);

    fixture
        .fake
        .unattached_devices_on_next_create(&["esp32", "camera"]);
    let served = Served::start(http::router(fixture.state.clone()), GRACE).await;
    let created = post_create(served.addr, "notice-create").await;
    let id = created_id(&created);
    let created_body: Value = serde_json::from_str(&created.body).expect("create JSON");
    assert!(
        created_body["device_notice"].is_null(),
        "the 202 answers before the container step runs: {}",
        created.body
    );

    wait_idle(&fixture.state, &id).await;
    let stored = row(&fixture.state, &id).expect("row");
    assert_eq!(
        stored.device_notice,
        Some(vec!["esp32".to_string(), "camera".to_string()])
    );

    let one = get_session(served.addr, &id).await;
    assert_eq!(one["device_notice"], serde_json::json!(["esp32", "camera"]));

    let listed = fetch(served.addr, "/api/sessions").await;
    assert_eq!(listed.status, 200, "{}", listed.body);
    let list: Value = serde_json::from_str(&listed.body).expect("list JSON");
    let element = list["sessions"]
        .as_array()
        .expect("sessions array")
        .iter()
        .find(|element| element["id"].as_str() == Some(id.as_str()))
        .expect("the created session is listed");
    assert_eq!(
        element["device_notice"],
        serde_json::json!(["esp32", "camera"])
    );

    let acked = post_ack(served.addr, &id).await;
    assert_eq!(acked.status, 204, "{}", acked.body);
    assert!(
        acked.body.is_empty(),
        "a 204 carries no body: {}",
        acked.body
    );
    let again = post_ack(served.addr, &id).await;
    assert_eq!(again.status, 204, "{}", again.body);
    assert!(
        again.body.is_empty(),
        "a 204 carries no body: {}",
        again.body
    );

    let after = row(&fixture.state, &id).expect("row");
    assert_eq!(after.device_notice, None);
    assert_eq!(after.status, Status::Idle, "the ack changed the state");
    assert_eq!(after.status_reason, None, "the ack changed the reason");
    let one = get_session(served.addr, &id).await;
    assert!(one["device_notice"].is_null(), "{one}");

    let missing_origin = post_ack_without_origin(served.addr, &id).await;
    assert_envelope(&missing_origin, 403, BAD_ORIGIN);

    let unknown = post_ack(served.addr, "0000000000000000").await;
    assert_envelope(&unknown, 404, NOT_FOUND);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn resume_does_not_record_a_device_notice() {
    let fixture = Fixture::new("resume");
    let served = Served::start(http::router(fixture.state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "notice-resume").await);
    wait_idle(&fixture.state, &id).await;

    fixture
        .state
        .transitioner()
        .apply(&id, Trigger::IdleStop, Some("idle_stop"))
        .await
        .expect("the session stops");
    fixture.fake.unattached_devices_on_next_create(&["esp32"]);

    let resumed = post_resume(served.addr, &id).await;
    assert_eq!(resumed.status, 202, "{}", resumed.body);
    wait_idle(&fixture.state, &id).await;

    let stored = row(&fixture.state, &id).expect("row");
    assert_eq!(stored.device_notice, None);
    let one = get_session(served.addr, &id).await;
    assert!(one["device_notice"].is_null(), "{one}");
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn update_repair_does_not_record_a_device_notice() {
    let fixture = Fixture::new("repair");
    let report_path = fixture._dir.file("data/update/report.json");
    std::fs::create_dir_all(report_path.parent().expect("report parent")).expect("update dir");
    std::fs::write(
        &report_path,
        r#"{"status":"failed","commit":null,"previous_commit":null,"started_at":1700000000,"finished_at":1700000042,"message":"boom"}"#,
    )
    .expect("report");
    fixture.fake.unattached_devices_on_next_create(&["camera"]);
    let served = Served::start(http::router(fixture.state.clone()), GRACE).await;

    let repaired = post_repair(served.addr, "notice-repair").await;
    let id = created_id(&repaired);
    wait_idle(&fixture.state, &id).await;

    let stored = row(&fixture.state, &id).expect("row");
    assert_eq!(stored.project, "holosmith");
    assert_eq!(stored.device_notice, None);
    let one = get_session(served.addr, &id).await;
    assert!(one["device_notice"].is_null(), "{one}");
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn an_error_transition_clears_an_unacknowledged_notice() {
    let fixture = Fixture::new("error");
    fixture
        .fake
        .unattached_devices_on_next_create(&["esp32", "camera"]);
    let served = Served::start(http::router(fixture.state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "notice-error").await);
    wait_idle(&fixture.state, &id).await;
    assert_eq!(
        row(&fixture.state, &id).expect("row").device_notice,
        Some(vec!["esp32".to_string(), "camera".to_string()])
    );

    fixture
        .state
        .transitioner()
        .apply(&id, Trigger::UnexpectedExit, Some("the container exited"))
        .await
        .expect("the session moves to error");

    let stored = row(&fixture.state, &id).expect("row");
    assert_eq!(stored.status, Status::Error);
    assert_eq!(stored.device_notice, None);
    let one = get_session(served.addr, &id).await;
    assert!(one["device_notice"].is_null(), "{one}");
    assert_eq!(one["status"].as_str(), Some("error"));
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn recovery_does_not_record_a_device_notice() {
    let fixture = Fixture::new("recovery");
    let served = Served::start(http::router(fixture.state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "notice-recovery").await);
    wait_idle(&fixture.state, &id).await;
    let creates_before = fixture
        .fake
        .operations()
        .iter()
        .filter(|operation| matches!(operation, Operation::CreateSession { .. }))
        .count();

    fixture.fake.unattached_devices_on_next_create(&["esp32"]);
    fixture.state.reconciler().run().await;
    wait_for("the recovered session settles idle", || {
        row(&fixture.state, &id).map(|row| row.status) == Some(Status::Idle)
    })
    .await;

    let creates_after = fixture
        .fake
        .operations()
        .iter()
        .filter(|operation| matches!(operation, Operation::CreateSession { .. }))
        .count();
    assert!(
        creates_after > creates_before,
        "recovery did not provision the live row"
    );
    let stored = row(&fixture.state, &id).expect("row");
    assert_eq!(stored.device_notice, None);
    let one = get_session(served.addr, &id).await;
    assert!(one["device_notice"].is_null(), "{one}");
    served.finish().await.expect("clean shutdown");
}
