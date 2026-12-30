//! Update HTTP surface: manifest kinds, guards, report relay/stale downgrade, log tail, trigger outcomes.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;
use holosmith_controller::backend::{Backends, BrokerBackend};
use holosmith_controller::broker_client::FakeBroker;
use holosmith_controller::config::Config;
use holosmith_controller::container::ContainerSettings;
use holosmith_controller::http::error::{
    BAD_BODY, BAD_CLIENT, BAD_HOST, BAD_IDEMPOTENCY_KEY, BAD_ORIGIN, CAP_REACHED, DISK_FLOOR,
    DRAINING, INTERNAL, MISSING_IDEMPOTENCY_KEY, PROJECT_MISSING, UNKNOWN_COMMIT,
    UPDATE_NOT_FAILED, UPDATE_RUNNING, UPDATE_UNAVAILABLE,
};
use holosmith_controller::http::{self, App, AppState, Guards, RouteKind};
use holosmith_controller::state::sessions::{Session, Status};
use holosmith_controller::update::{LOG_TAIL_BYTES, Update};
use holosmith_core::broker_protocol::{ExistsSubject, Operation, Outcome, UPDATER_CONTAINER_NAME};

mod support;
use support::{
    Response, Served, TempDir, fast_stub, fetch, head, repository, request, update_state, with_stub,
};

const ORIGIN: &str = "http://localhost:8080";
const LOOPBACK: &str = "127.0.0.1";

const MUTATING_HEADERS: &[(&str, &str)] = &[
    ("Host", LOOPBACK),
    ("Origin", ORIGIN),
    ("Content-Type", "application/json"),
    ("X-Holosmith-Client", "1"),
];

const IDLE_BODY: &str = r#"{"status":"idle","commit":null,"previous_commit":null,"started_at":null,"finished_at":null,"message":null}"#;

struct Fixture {
    _dir: TempDir,
    data: PathBuf,
    projects: PathBuf,
    broker: Arc<FakeBroker>,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let dir = TempDir::new(&format!("update-api-{label}"));
        let data = dir.path().join("data");
        let projects = dir.path().join("projects");
        std::fs::create_dir_all(data.join("update")).expect("update dir");
        std::fs::create_dir_all(&projects).expect("projects");
        let broker = Arc::new(FakeBroker::new());
        Self {
            _dir: dir,
            data,
            projects,
            broker,
        }
    }

    fn config(&self) -> Config {
        Config {
            data_root: self.data.clone(),
            projects_root: self.projects.clone(),
            base_image: "holosmith-base:test".to_string(),
            ..Config::default()
        }
    }

    fn update(&self) -> Update {
        Update::new(self.data.clone(), Some(self.broker.clone()))
    }

    fn update_without_broker(&self) -> Update {
        Update::new(self.data.clone(), None)
    }

    fn state(&self, update: Update) -> AppState {
        update_state(&self._dir, self.config(), update)
    }

    async fn start_state(&self, state: AppState) -> Served {
        Served::start_with(
            http::router(state),
            Guards::from_config(&self.config()),
            Duration::from_secs(10),
        )
        .await
    }

    async fn start(&self, update: Update) -> Served {
        self.start_state(self.state(update)).await
    }

    fn create_project(&self) -> PathBuf {
        let repo = self.projects.join("holosmith");
        repository(&repo);
        repo
    }

    fn evidence_dir(&self, id: &str) -> PathBuf {
        self.data.join("sessions").join(id).join("pi-home/update")
    }

    fn write_report(&self, body: &str) -> PathBuf {
        let path = self.data.join("update/report.json");
        std::fs::write(&path, body).expect("report written");
        path
    }

    fn write_log(&self, body: &str) -> PathBuf {
        let path = self.data.join("update/update.log");
        std::fs::write(&path, body).expect("log written");
        path
    }
}

async fn post_update(addr: std::net::SocketAddr, headers: &[(&str, &str)]) -> Response {
    let mut text = String::from("POST /api/update HTTP/1.1\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str("Content-Length: 0\r\nConnection: close\r\n\r\n");
    request(addr, &text).await
}

fn body_json(response: &Response) -> serde_json::Value {
    serde_json::from_str(&response.body).expect("JSON body")
}

fn updater_exists(exists: bool) -> (Operation, Outcome) {
    (
        Operation::Exists {
            subject: ExistsSubject::Container,
            name: UPDATER_CONTAINER_NAME.to_string(),
        },
        Outcome::Exists { exists },
    )
}

#[test]
fn the_manifest_records_the_update_reads_and_mutating_routes() {
    let fixture = Fixture::new("manifest");
    let state = update_state(&fixture._dir, fixture.config(), fixture.update());
    let app = App::new(http::router(state), Guards::from_config(&fixture.config()));
    let routes: Vec<(String, Method, RouteKind)> = app
        .manifest()
        .iter()
        .filter(|entry| entry.path.starts_with("/api/update"))
        .map(|entry| (entry.path.clone(), entry.method.clone(), entry.kind))
        .collect();
    assert_eq!(
        routes,
        [
            ("/api/update".to_string(), Method::GET, RouteKind::ReadOnly),
            ("/api/update".to_string(), Method::POST, RouteKind::Mutating),
            (
                "/api/update/repair".to_string(),
                Method::POST,
                RouteKind::Mutating
            ),
            (
                "/api/update/log".to_string(),
                Method::GET,
                RouteKind::ReadOnly
            ),
        ]
    );
    assert!(
        !app.manifest()
            .iter()
            .any(|entry| entry.path.contains("/api/update/candidate")),
        "a candidate route exists"
    );
    assert!(
        !app.manifest()
            .iter()
            .any(|entry| entry.path.contains("prompt")),
        "a prompt route exists; the update sheet sends the repair message into the terminal"
    );
}

#[tokio::test]
async fn the_trigger_is_refused_without_the_mutation_headers() {
    let fixture = Fixture::new("guards");
    let served = fixture.start(fixture.update()).await;

    let missing_origin =
        post_update(served.addr, &[("Host", LOOPBACK), ("Content-Length", "0")]).await;
    assert_eq!(missing_origin.status, 403);
    assert_eq!(body_json(&missing_origin)["code"], BAD_ORIGIN);

    let missing_client = post_update(
        served.addr,
        &[
            ("Host", LOOPBACK),
            ("Origin", ORIGIN),
            ("Content-Type", "application/json"),
        ],
    )
    .await;
    assert_eq!(missing_client.status, 403);
    assert_eq!(body_json(&missing_client)["code"], BAD_CLIENT);

    let bad_host = [
        ("Host", "evil.example"),
        ("Origin", ORIGIN),
        ("Content-Type", "application/json"),
        ("X-Holosmith-Client", "1"),
    ];
    let response = post_update(served.addr, &bad_host).await;
    assert_eq!(response.status, 403);
    assert_eq!(body_json(&response)["code"], BAD_HOST);

    let accepted = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    assert_eq!(body_json(&accepted), serde_json::json!({"started": true}));
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_answers_idle_with_no_report_and_needs_no_mutation_headers() {
    let fixture = Fixture::new("idle");
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.body, IDLE_BODY);
    assert_eq!(fixture.broker.operations(), Vec::new());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_relays_the_report_file_across_a_controller_restart() {
    let fixture = Fixture::new("relay");
    let report = r#"{"status":"succeeded","commit":"abc1234","previous_commit":"def5678","started_at":1700000000,"finished_at":1700000042,"message":"deployed abc1234"}"#;
    fixture.write_report(report);
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    assert_eq!(
        body_json(&response),
        serde_json::json!({
            "status": "succeeded",
            "commit": "abc1234",
            "previous_commit": "def5678",
            "started_at": 1700000000,
            "finished_at": 1700000042,
            "message": "deployed abc1234",
        })
    );
    served.finish().await.expect("clean shutdown");

    // A fresh state over the same data root answers the same report: it survives the updater's restart.
    let served = fixture.start(fixture.update()).await;
    let again = fetch(served.addr, "/api/update").await;
    assert_eq!(again.status, 200);
    assert_eq!(body_json(&again), body_json(&response));
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_downgrades_a_stale_running_report_without_writing_the_file() {
    let fixture = Fixture::new("stale");
    let path = fixture.write_report(
        r#"{"status":"running","commit":"abc1234","previous_commit":"def5678","started_at":1700000000,"finished_at":null,"message":null}"#,
    );
    let before = std::fs::read(&path).expect("report bytes");
    let (exists, outcome) = updater_exists(false);
    fixture.broker.respond(exists.clone(), outcome);
    let served = fixture.start(fixture.update()).await;

    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["status"], "failed");
    assert_eq!(body["commit"], "abc1234");
    assert_eq!(body["previous_commit"], "def5678");
    assert_eq!(body["started_at"], 1700000000);
    assert!(body["finished_at"].as_u64().is_some(), "{}", response.body);
    assert_eq!(
        body["message"],
        "the updater container is gone, so it stopped without writing a result"
    );
    assert_eq!(std::fs::read(&path).expect("report bytes"), before);
    assert!(
        fixture
            .broker
            .operations()
            .iter()
            .any(|operation| operation == &exists),
        "{:?}",
        fixture.broker.operations()
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_leaves_a_running_report_running_when_the_container_exists() {
    let fixture = Fixture::new("running-exists");
    fixture.write_report(
        r#"{"status":"running","commit":"abc1234","previous_commit":"def5678","started_at":1700000000,"finished_at":null,"message":null}"#,
    );
    let (exists, outcome) = updater_exists(true);
    fixture.broker.respond(exists, outcome);
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["status"], "running");
    assert_eq!(body["finished_at"], serde_json::Value::Null);
    assert_eq!(body["commit"], "abc1234");
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_leaves_a_running_report_running_when_the_broker_fails() {
    let fixture = Fixture::new("running-broker-down");
    fixture.write_report(
        r#"{"status":"running","commit":"abc1234","started_at":1700000000,"finished_at":null,"message":null}"#,
    );
    fixture
        .broker
        .fail_next("broker_unavailable", "the broker is down");
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["status"], "running");
    assert_eq!(body["commit"], "abc1234");
    assert_eq!(body["finished_at"], serde_json::Value::Null);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_answers_idle_for_a_malformed_report() {
    let fixture = Fixture::new("malformed");
    fixture.write_report("{not json");
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.body, IDLE_BODY);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_log_answers_the_log_file_or_empty_text() {
    let fixture = Fixture::new("log");
    let served = fixture.start(fixture.update()).await;

    let missing = fetch(served.addr, "/api/update/log").await;
    assert_eq!(missing.status, 200);
    assert_eq!(
        missing.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(missing.body, "");

    let log = "step one\nstep two\n\u{00e9}\n";
    fixture.write_log(log);
    let response = fetch(served.addr, "/api/update/log").await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(response.body, log);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn post_update_answers_202_started_and_sends_one_launch_operation() {
    let fixture = Fixture::new("post-started");
    let served = fixture.start(fixture.update()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 202, "{}", response.body);
    assert_eq!(body_json(&response), serde_json::json!({"started": true}));
    assert_eq!(fixture.broker.operations(), vec![Operation::LaunchUpdater]);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn post_update_maps_update_running_to_409() {
    let fixture = Fixture::new("post-running");
    let sentence = "the updater container holosmith-updater already exists, so an update is already in progress";
    fixture.broker.fail_next("update_running", sentence);
    let served = fixture.start(fixture.update()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], UPDATE_RUNNING);
    assert_eq!(body["message"], sentence);
    assert_eq!(fixture.broker.operations(), vec![Operation::LaunchUpdater]);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn post_update_maps_other_refusals_and_a_missing_broker_to_409_unavailable() {
    let fixture = Fixture::new("post-refused");
    let sentence = "the Docker daemon could not complete the run container operation";
    fixture.broker.fail_next("docker_failed", sentence);
    let served = fixture.start(fixture.update()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], UPDATE_UNAVAILABLE);
    assert_eq!(body["message"], sentence);
    served.finish().await.expect("clean shutdown");

    let fixture = Fixture::new("post-no-broker");
    let served = fixture.start(fixture.update_without_broker()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], UPDATE_UNAVAILABLE);
    assert!(
        body["message"]
            .as_str()
            .expect("message")
            .contains("broker"),
        "{}",
        response.body
    );
    assert_eq!(fixture.broker.operations(), Vec::new());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_draining_machine_refuses_the_update_trigger_with_503_draining() {
    let fixture = Fixture::new("drain");
    let state = update_state(&fixture._dir, fixture.config(), fixture.update());
    state.drain.begin();
    let served = Served::start_with(
        http::router(state),
        Guards::from_config(&fixture.config()),
        Duration::from_secs(10),
    )
    .await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 503, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], DRAINING);
    assert_eq!(fixture.broker.operations(), Vec::new());
    served.finish().await.expect("clean shutdown");
}

// ---- update repair session (ADR-0216) -------------------------------------------------

const CREATE_BODY: &str =
    r#"{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}"#;

async fn post_repair_request(
    addr: std::net::SocketAddr,
    headers: &[(&str, &str)],
    body: &str,
) -> Response {
    let mut text = String::from("POST /api/update/repair HTTP/1.1\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    request(addr, &text).await
}

async fn post_repair_keys(addr: std::net::SocketAddr, keys: &[&str], body: &str) -> Response {
    let mut text = String::from("POST /api/update/repair HTTP/1.1\r\n");
    for (name, value) in MUTATING_HEADERS {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    for key in keys {
        text.push_str(&format!("Idempotency-Key: {key}\r\n"));
    }
    text.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    request(addr, &text).await
}

async fn post_repair(addr: std::net::SocketAddr, key: Option<&str>, body: &str) -> Response {
    match key {
        Some(key) => post_repair_keys(addr, &[key], body).await,
        None => post_repair_keys(addr, &[], body).await,
    }
}

async fn post_create_session(addr: std::net::SocketAddr, key: &str) -> Response {
    let text = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nIdempotency-Key: {key}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{CREATE_BODY}",
        CREATE_BODY.len()
    );
    request(addr, &text).await
}

fn assert_refusal(response: &Response, status: u16, code: &str) -> serde_json::Value {
    assert_eq!(response.status, status, "{}", response.body);
    assert_eq!(
        response.header("content-type"),
        Some("application/json"),
        "{}",
        response.body
    );
    let body: serde_json::Value =
        serde_json::from_str(&response.body).expect("an envelope is JSON");
    let object = body.as_object().expect("an envelope is an object");
    assert_eq!(
        object.len(),
        2,
        "the envelope is exactly code and message: {}",
        response.body
    );
    assert_eq!(object["code"], code, "{}", response.body);
    assert!(
        object["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "the envelope carries no message: {}",
        response.body
    );
    body
}

fn assert_created(response: &Response) -> (String, serde_json::Value) {
    assert_eq!(response.status, 202, "{}", response.body);
    assert_eq!(response.header("content-type"), Some("application/json"));
    let body: serde_json::Value =
        serde_json::from_str(&response.body).expect("a create answers JSON");
    let id = body["id"]
        .as_str()
        .expect("the response names an id")
        .to_string();
    let location = format!("/api/sessions/{id}");
    assert_eq!(response.header("location"), Some(location.as_str()));
    assert_eq!(body["status"].as_str(), Some("starting"));
    (id, body)
}

fn locked_row(state: &AppState, id: &str) -> Session {
    let database = state
        .database
        .lock()
        .expect("the test's database is not poisoned");
    database
        .sessions()
        .get(id)
        .expect("the read succeeds")
        .expect("the row exists")
}

fn session_count(state: &AppState) -> usize {
    let database = state
        .database
        .lock()
        .expect("the test's database is not poisoned");
    database.sessions().list(None).expect("rows read").len()
}

fn prepared_entries(fixture: &Fixture) -> Vec<String> {
    match std::fs::read_dir(fixture.data.join("sessions")) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .map(|entry| {
                    entry
                        .expect("a sessions entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            names.sort();
            names
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("the sessions directory is unreadable: {error}"),
    }
}

async fn wait_idle(state: &AppState, id: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while locked_row(state, id).status != Status::Idle {
        assert!(
            std::time::Instant::now() < deadline,
            "the session never reached idle"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn report_json(
    status: &str,
    commit: Option<&str>,
    previous_commit: Option<&str>,
    started_at: u64,
    finished_at: Option<u64>,
    message: &str,
) -> String {
    serde_json::json!({
        "status": status,
        "commit": commit,
        "previous_commit": previous_commit,
        "started_at": started_at,
        "finished_at": finished_at,
        "message": message,
    })
    .to_string()
}

fn failed_report(commit: Option<&str>) -> String {
    report_json(
        "failed",
        commit,
        None,
        1_700_000_000,
        Some(1_700_000_042),
        "boom",
    )
}

#[tokio::test]
async fn the_repair_route_is_refused_without_the_mutation_headers() {
    let fixture = Fixture::new("repair-guards");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let missing_origin = post_repair_request(served.addr, &[("Host", LOOPBACK)], "{}").await;
    assert_refusal(&missing_origin, 403, BAD_ORIGIN);

    let missing_client = post_repair_request(
        served.addr,
        &[
            ("Host", LOOPBACK),
            ("Origin", ORIGIN),
            ("Content-Type", "application/json"),
            ("Idempotency-Key", "k"),
        ],
        "{}",
    )
    .await;
    assert_refusal(&missing_client, 403, BAD_CLIENT);

    let wrong_content_type = post_repair_request(
        served.addr,
        &[
            ("Host", LOOPBACK),
            ("Origin", ORIGIN),
            ("Content-Type", "text/plain"),
            ("X-Holosmith-Client", "1"),
            ("Idempotency-Key", "k"),
        ],
        "{}",
    )
    .await;
    assert_refusal(&wrong_content_type, 403, BAD_CLIENT);

    let bad_host = post_repair_request(
        served.addr,
        &[
            ("Host", "evil.example"),
            ("Origin", ORIGIN),
            ("Content-Type", "application/json"),
            ("X-Holosmith-Client", "1"),
            ("Idempotency-Key", "k"),
        ],
        "{}",
    )
    .await;
    assert_refusal(&bad_host, 403, BAD_HOST);

    assert_eq!(session_count(&state), 0, "a guarded request wrote a row");
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_body_must_be_an_empty_json_object() {
    let fixture = Fixture::new("repair-body");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    for body in [
        "not json",
        "",
        "[]",
        "null",
        "42",
        "true",
        r#"{"project":"holosmith"}"#,
        r#"{"extra":1}"#,
    ] {
        let response = post_repair(served.addr, Some("body"), body).await;
        let envelope = assert_refusal(&response, 422, BAD_BODY);
        let message = envelope["message"].as_str().expect("a message");
        assert!(
            message.contains("empty") && message.contains("{}"),
            "the sentence is not the repair body's: {message}"
        );
    }
    let oversized = "a".repeat(2 * 1024 * 1024 + 64 * 1024);
    let response = post_repair(served.addr, Some("oversized"), &oversized).await;
    assert_refusal(&response, 422, BAD_BODY);

    assert_eq!(session_count(&state), 0, "a refused body wrote a row");
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_requires_one_bounded_idempotency_key() {
    let fixture = Fixture::new("repair-key");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let missing = post_repair(served.addr, None, "{}").await;
    assert_refusal(&missing, 422, MISSING_IDEMPOTENCY_KEY);

    let empty = post_repair(served.addr, Some(""), "{}").await;
    assert_refusal(&empty, 422, MISSING_IDEMPOTENCY_KEY);

    let too_long = "k".repeat(201);
    let long = post_repair(served.addr, Some(&too_long), "{}").await;
    assert_refusal(&long, 422, BAD_IDEMPOTENCY_KEY);

    let repeated = post_repair_keys(served.addr, &["one", "two"], "{}").await;
    assert_refusal(&repeated, 422, BAD_IDEMPOTENCY_KEY);

    // Body shape is decided before the key, as it is for `POST /api/sessions`.
    let bad_body = post_repair(served.addr, None, r#"{"extra":1}"#).await;
    assert_refusal(&bad_body, 422, BAD_BODY);

    assert_eq!(session_count(&state), 0, "a refused key wrote a row");
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_accepts_a_failed_update_and_answers_the_fixed_session_with_evidence() {
    let fixture = Fixture::new("repair-failed");
    fixture.create_project();
    let report = failed_report(None);
    fixture.write_report(&report);
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("repair-key"), "{}").await;
    let (id, body) = assert_created(&response);
    let row = locked_row(&state, &id);
    assert_eq!(row.project, "holosmith");
    assert_eq!(row.model, "deepseek-v4.1-flash");
    assert_eq!(row.thinking, "high");
    assert!(!row.network);
    assert_eq!(row.client_key.as_deref(), Some("repair-key"));
    assert_eq!(row.base_commit, None, "an absent commit falls back to HEAD");
    assert_eq!(row.status, Status::Starting);

    let object = body.as_object().expect("the response is an object");
    assert_eq!(
        object.len(),
        18,
        "the response is the session row plus events: {}",
        response.body
    );
    assert!(
        body["device_notice"].is_null(),
        "a repair create carries no device notice: {}",
        response.body
    );
    assert_eq!(body["project"].as_str(), Some("holosmith"));
    assert_eq!(body["model"].as_str(), Some("deepseek-v4.1-flash"));
    assert_eq!(body["thinking"].as_str(), Some("high"));
    assert_eq!(body["network"].as_bool(), Some(false));
    assert_eq!(
        body["events"].as_str(),
        Some(format!("/api/sessions/{id}/events").as_str())
    );

    let evidence = fixture.evidence_dir(&id);
    let snapshot: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(evidence.join("report.json")).expect("evidence report reads"),
    )
    .expect("evidence report is JSON");
    assert_eq!(
        snapshot,
        serde_json::from_str::<serde_json::Value>(&report).expect("source report is JSON")
    );
    assert_eq!(
        std::fs::read(evidence.join("update.log")).expect("evidence log reads"),
        Vec::<u8>::new(),
        "a missing source log snapshots as an empty file"
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_accepts_a_rolled_back_update_at_its_commit() {
    let fixture = Fixture::new("repair-rolled-back");
    let repo = fixture.create_project();
    let commit = head(&repo);
    let report = report_json(
        "rolled_back",
        Some(&commit),
        None,
        1_700_000_000,
        Some(1_700_000_042),
        "rolled back",
    );
    fixture.write_report(&report);
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("rolled-back"), "{}").await;
    let (id, _) = assert_created(&response);
    let row = locked_row(&state, &id);
    assert_eq!(row.base_commit.as_deref(), Some(commit.as_str()));
    let snapshot: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.evidence_dir(&id).join("report.json"))
            .expect("evidence report reads"),
    )
    .expect("evidence report is JSON");
    assert_eq!(snapshot["status"], "rolled_back");
    assert_eq!(snapshot["commit"], commit);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_refuses_reports_that_are_not_failed_or_rolled_back() {
    let fixture = Fixture::new("repair-status");
    fixture.create_project();
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    fixture.write_report(&report_json(
        "succeeded",
        None,
        None,
        1_700_000_000,
        Some(1_700_000_042),
        "done",
    ));
    let succeeded = post_repair(served.addr, Some("succeeded"), "{}").await;
    let envelope = assert_refusal(&succeeded, 409, UPDATE_NOT_FAILED);
    assert!(
        envelope["message"]
            .as_str()
            .is_some_and(|message| message.contains("succeeded")),
        "{}",
        succeeded.body
    );

    fixture.write_report(&report_json(
        "running",
        None,
        None,
        1_700_000_000,
        None,
        "updating",
    ));
    let (exists, outcome) = updater_exists(true);
    fixture.broker.respond(exists, outcome);
    let running = post_repair(served.addr, Some("running"), "{}").await;
    let envelope = assert_refusal(&running, 409, UPDATE_NOT_FAILED);
    assert!(
        envelope["message"]
            .as_str()
            .is_some_and(|message| message.contains("running")),
        "{}",
        running.body
    );

    fixture.write_report(&report_json(
        "mystery",
        None,
        None,
        1_700_000_000,
        Some(1_700_000_042),
        "unknown",
    ));
    let mystery = post_repair(served.addr, Some("mystery"), "{}").await;
    let envelope = assert_refusal(&mystery, 409, UPDATE_NOT_FAILED);
    assert!(
        envelope["message"]
            .as_str()
            .is_some_and(|message| message.contains("mystery")),
        "{}",
        mystery.body
    );

    fixture.write_report("{not json");
    let corrupt = post_repair(served.addr, Some("corrupt"), "{}").await;
    let envelope = assert_refusal(&corrupt, 409, UPDATE_NOT_FAILED);
    assert!(
        envelope["message"]
            .as_str()
            .is_some_and(|message| message.contains("idle")),
        "{}",
        corrupt.body
    );

    std::fs::remove_file(fixture.data.join("update/report.json")).expect("report removed");
    let absent = post_repair(served.addr, Some("absent"), "{}").await;
    assert_refusal(&absent, 409, UPDATE_NOT_FAILED);

    assert_eq!(session_count(&state), 0, "a refused report wrote a row");
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_accepts_a_stale_running_report_and_snapshots_the_downgraded_report() {
    let fixture = Fixture::new("repair-stale");
    let repo = fixture.create_project();
    let commit = head(&repo);
    let running = report_json(
        "running",
        Some(&commit),
        Some(&commit),
        1_700_000_000,
        None,
        "updating",
    );
    let path = fixture.write_report(&running);
    let (exists, outcome) = updater_exists(false);
    fixture.broker.respond(exists, outcome);
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("stale"), "{}").await;
    let (id, _) = assert_created(&response);
    let row = locked_row(&state, &id);
    assert_eq!(row.base_commit.as_deref(), Some(commit.as_str()));

    let snapshot: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.evidence_dir(&id).join("report.json"))
            .expect("evidence report reads"),
    )
    .expect("evidence report is JSON");
    assert_eq!(snapshot["status"], "failed");
    assert_eq!(snapshot["commit"], commit);
    assert_eq!(snapshot["previous_commit"], commit);
    assert_eq!(snapshot["started_at"], 1_700_000_000);
    assert!(
        snapshot["finished_at"].as_u64().is_some(),
        "the downgraded report has no finish time: {snapshot}"
    );
    assert_eq!(
        snapshot["message"],
        "the updater container is gone, so it stopped without writing a result"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("source report reads"),
        running,
        "the stale downgrade rewrote the source report"
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_refuses_a_missing_holosmith_project_with_409_project_missing() {
    let fixture = Fixture::new("repair-project-missing");
    fixture.write_report(&failed_report(None));
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("missing-project"), "{}").await;
    let envelope = assert_refusal(&response, 409, PROJECT_MISSING);
    let expected_path = fixture.projects.join("holosmith").display().to_string();
    let message = envelope["message"].as_str().expect("a message");
    assert!(
        message.contains("holosmith") && message.contains(&expected_path),
        "the sentence does not name the project and path: {message}"
    );
    assert_eq!(session_count(&state), 0, "a missing project wrote a row");
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_refuses_a_project_the_create_would_refuse() {
    let fixture = Fixture::new("repair-project-refusal");
    let repo = fixture.create_project();
    std::fs::write(
        repo.join(".gitmodules"),
        "[submodule \"dep\"]\n\tpath = dep\n\turl = ../dep\n",
    )
    .expect(".gitmodules is writable");
    fixture.write_report(&failed_report(None));
    let config = fixture.config();
    let mut state = fixture.state(fixture.update());
    state.backend = Backends::broker(BrokerBackend::for_test(
        ContainerSettings::of(&config),
        fixture.broker.clone(),
    ));
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("project-refusal"), "{}").await;
    assert_refusal(&response, 422, "submodules_present");
    assert_eq!(session_count(&state), 0, "a refused project wrote a row");
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_checks_the_report_commit_in_the_project_repository() {
    let fixture = Fixture::new("repair-commit");
    let repo = fixture.create_project();
    let commit = head(&repo);
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;
    let expected_repo = fixture.projects.join("holosmith").display().to_string();

    let missing = "0123456789abcdef0123456789abcdef01234567";
    fixture.write_report(&failed_report(Some(missing)));
    let response = post_repair(served.addr, Some("missing-commit"), "{}").await;
    let envelope = assert_refusal(&response, 409, UNKNOWN_COMMIT);
    let message = envelope["message"].as_str().expect("a message");
    assert!(
        message.contains(missing) && message.contains(&expected_repo),
        "the sentence does not name the commit and repository: {message}"
    );
    assert_eq!(session_count(&state), 0);
    assert!(prepared_entries(&fixture).is_empty());

    for (key, invalid) in [
        ("flag-like", "--upload-pack=evil"),
        ("non-hex", "not-a-commit"),
        ("short", &commit[..7]),
    ] {
        fixture.write_report(&failed_report(Some(invalid)));
        let response = post_repair(served.addr, Some(key), "{}").await;
        let envelope = assert_refusal(&response, 409, UNKNOWN_COMMIT);
        let message = envelope["message"].as_str().expect("a message");
        assert!(
            message.contains(invalid) && message.contains(&expected_repo),
            "{invalid:?}: {message}"
        );
        assert_eq!(session_count(&state), 0, "{invalid:?} wrote a row");
        assert!(prepared_entries(&fixture).is_empty(), "{invalid:?}");
    }

    fixture.write_report(&failed_report(Some(&commit)));
    let response = post_repair(served.addr, Some("head"), "{}").await;
    let (id, _) = assert_created(&response);
    assert_eq!(
        locked_row(&state, &id).base_commit.as_deref(),
        Some(commit.as_str())
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_snapshots_the_full_log_past_the_tail_bound() {
    let fixture = Fixture::new("repair-full-log");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let mut log = vec![b'a'; LOG_TAIL_BYTES as usize + 4096];
    let tail_start = log.len() - 8;
    log[..9].copy_from_slice(b"THE-START");
    log[tail_start..].copy_from_slice(b"THE-END\n");
    std::fs::write(fixture.data.join("update/update.log"), &log).expect("log written");
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state).await;

    let response = post_repair(served.addr, Some("full-log"), "{}").await;
    let (id, _) = assert_created(&response);
    let written =
        std::fs::read(fixture.evidence_dir(&id).join("update.log")).expect("evidence log reads");
    assert_eq!(
        written, log,
        "the evidence snapshot did not keep the full log"
    );
    assert!(
        written.len() > LOG_TAIL_BYTES as usize,
        "the snapshot was bounded to the tail"
    );
    let tail = fetch(served.addr, "/api/update/log").await;
    assert_eq!(tail.status, 200);
    assert_eq!(tail.bytes.len(), LOG_TAIL_BYTES as usize);
    assert_ne!(
        tail.bytes, written,
        "GET /api/update/log returned the full log"
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_evidence_failure_writes_no_row_and_removes_the_prepared_session_dir() {
    let fixture = Fixture::new("repair-evidence-failure");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    std::fs::create_dir_all(fixture.data.join("update/update.log"))
        .expect("a directory where the log belongs");
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("evidence-failure"), "{}").await;
    assert_refusal(&response, 500, INTERNAL);
    assert_eq!(session_count(&state), 0, "a failed snapshot wrote a row");
    assert!(
        prepared_entries(&fixture).is_empty(),
        "the prepared session directory was left behind: {:?}",
        prepared_entries(&fixture)
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_retry_answers_the_existing_row_after_the_report_changed_and_a_drain_began() {
    let fixture = Fixture::new("repair-retry");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let state = fixture.state(fixture.update());
    let drain = state.drain.clone();
    let served = fixture.start_state(state.clone()).await;

    let first = post_repair(served.addr, Some("retry"), "{}").await;
    let (id, _) = assert_created(&first);
    let first_evidence = std::fs::read_to_string(fixture.evidence_dir(&id).join("report.json"))
        .expect("evidence report reads");

    fixture.write_report(&report_json(
        "succeeded",
        None,
        None,
        1_700_000_000,
        Some(1_700_000_100),
        "done",
    ));
    assert!(drain.begin(), "the drain begins");

    let retry = post_repair(served.addr, Some("retry"), "{}").await;
    let (retry_id, retry_body) = assert_created(&retry);
    assert_eq!(retry_id, id, "the retry created a second session");
    assert_eq!(retry_body["project"].as_str(), Some("holosmith"));
    assert_eq!(session_count(&state), 1, "the retry wrote a second row");
    assert_eq!(
        std::fs::read_to_string(fixture.evidence_dir(&id).join("report.json"))
            .expect("evidence report reads"),
        first_evidence,
        "the retry rewrote the evidence snapshot"
    );

    let fresh = post_repair(served.addr, Some("fresh"), "{}").await;
    assert_refusal(&fresh, 503, DRAINING);
    assert_eq!(session_count(&state), 1);
    assert_eq!(prepared_entries(&fixture), vec![id]);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn concurrent_repair_requests_with_one_key_share_one_session_and_leave_no_stray_evidence() {
    let fixture = Fixture::new("repair-concurrent");
    let repo = fixture.create_project();
    let commit = head(&repo);
    fixture.write_report(&failed_report(Some(&commit)));
    let state = fixture.state(fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let (first, second) = tokio::join!(
        post_repair(served.addr, Some("same-key"), "{}"),
        post_repair(served.addr, Some("same-key"), "{}"),
    );
    let (first_id, _) = assert_created(&first);
    let (second_id, _) = assert_created(&second);
    assert_eq!(
        first_id, second_id,
        "concurrent same-key repairs created two sessions"
    );
    assert_eq!(session_count(&state), 1, "one key wrote more than one row");
    assert_eq!(
        prepared_entries(&fixture),
        vec![first_id.clone()],
        "a losing concurrent repair left its prepared evidence behind"
    );
    let evidence = fixture.evidence_dir(&first_id);
    let snapshot: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(evidence.join("report.json")).expect("evidence report reads"),
    )
    .expect("evidence report is JSON");
    assert_eq!(snapshot["status"], "failed");
    assert_eq!(snapshot["commit"], commit);
    assert!(evidence.join("update.log").is_file());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_on_a_draining_machine_is_503_draining_and_creates_nothing() {
    let fixture = Fixture::new("repair-drain");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let state = fixture.state(fixture.update());
    state.drain.begin();
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("drain"), "{}").await;
    assert_refusal(&response, 503, DRAINING);
    assert_eq!(session_count(&state), 0);
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_below_the_disk_floor_is_507_disk_floor_and_creates_nothing() {
    let fixture = Fixture::new("repair-disk");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let config = Config {
        min_free_gb: 1_000_000,
        ..fixture.config()
    };
    let mut state = with_stub(
        update_state(&fixture._dir, config, fixture.update()),
        fast_stub(),
    );
    state.runtime = holosmith_controller::runtime::Runtime::started(
        holosmith_controller::runtime::Backend::Docker,
    );
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("disk"), "{}").await;
    assert_refusal(&response, 507, DISK_FLOOR);
    assert_eq!(session_count(&state), 0, "the refusal wrote a row");
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_evicts_an_idle_session_and_refuses_when_nothing_is_idle() {
    let fixture = Fixture::new("repair-evict");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let config = Config {
        max_live_sessions: 1,
        ..fixture.config()
    };
    let state = with_stub(
        update_state(&fixture._dir, config, fixture.update()),
        fast_stub(),
    );
    let served = fixture.start_state(state.clone()).await;

    let filler = post_create_session(served.addr, "filler").await;
    let (filler_id, _) = assert_created(&filler);
    wait_idle(&state, &filler_id).await;

    let response = post_repair(served.addr, Some("repair"), "{}").await;
    let (repair_id, _) = assert_created(&response);
    assert_ne!(repair_id, filler_id);
    let victim = locked_row(&state, &filler_id);
    assert_eq!(victim.status, Status::Stopped);
    assert_eq!(victim.status_reason.as_deref(), Some("evicted"));
    assert_eq!(locked_row(&state, &repair_id).status, Status::Starting);
    assert_eq!(session_count(&state), 2);
    served.finish().await.expect("clean shutdown");

    let fixture = Fixture::new("repair-cap");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let config = Config {
        max_live_sessions: 1,
        ..fixture.config()
    };
    let state = update_state(&fixture._dir, config, fixture.update());
    let served = fixture.start_state(state.clone()).await;
    let filler = post_create_session(served.addr, "filler").await;
    let (filler_id, _) = assert_created(&filler);

    let response = post_repair(served.addr, Some("repair"), "{}").await;
    assert_refusal(&response, 409, CAP_REACHED);
    assert_eq!(locked_row(&state, &filler_id).status, Status::Starting);
    assert_eq!(session_count(&state), 1);
    assert!(
        prepared_entries(&fixture).is_empty(),
        "the cap refusal left prepared evidence: {:?}",
        prepared_entries(&fixture)
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_refused_repair_does_not_evict_an_idle_session_at_the_cap() {
    let fixture = Fixture::new("repair-no-evict");
    fixture.create_project();
    let config = Config {
        max_live_sessions: 1,
        ..fixture.config()
    };
    let state = with_stub(
        update_state(&fixture._dir, config, fixture.update()),
        fast_stub(),
    );
    let served = fixture.start_state(state.clone()).await;
    let filler = post_create_session(served.addr, "filler").await;
    let (filler_id, _) = assert_created(&filler);
    wait_idle(&state, &filler_id).await;

    fixture.write_report(&report_json(
        "succeeded",
        None,
        None,
        1_700_000_000,
        Some(1_700_000_042),
        "done",
    ));
    let response = post_repair(served.addr, Some("refused"), "{}").await;
    assert_refusal(&response, 409, UPDATE_NOT_FAILED);
    assert_eq!(
        locked_row(&state, &filler_id).status,
        Status::Idle,
        "the refusal evicted the idle session"
    );
    assert_eq!(session_count(&state), 1);
    assert!(prepared_entries(&fixture).is_empty());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn repair_takes_the_projects_daily_backup_before_answering() {
    let fixture = Fixture::new("repair-backup");
    fixture.create_project();
    fixture.write_report(&failed_report(None));
    let config = Config {
        project_backup: true,
        ..fixture.config()
    };
    let state = update_state(&fixture._dir, config, fixture.update());
    let served = fixture.start_state(state.clone()).await;

    let response = post_repair(served.addr, Some("backup"), "{}").await;
    let (id, _) = assert_created(&response);
    assert_eq!(locked_row(&state, &id).project, "holosmith");
    let backups = std::fs::read_dir(fixture.data.join("backups"))
        .expect("the backups directory exists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>();
    assert!(
        backups
            .iter()
            .any(|name| name.starts_with("holosmith-") && name.ends_with(".bundle")),
        "no project bundle was taken: {backups:?}"
    );
    served.finish().await.expect("clean shutdown");
}
